import { lazy, Suspense, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getVersion } from "@tauri-apps/api/app";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { openUrl } from "@tauri-apps/plugin-opener";
import Markdown from "react-markdown";
import remarkGfm from "remark-gfm";
import "@xterm/xterm/css/xterm.css";
import "../App.css";
import "./hub.css";
import { getDarkModeAccentColor } from "../color";
import type { AgentProvider, GlobalConfig, ThemeMode } from "../types";
import { getDarkTheme, getLightTheme } from "../types";
import { isCodexImagePaste } from "./imagePaste";
import { isNewerVersion } from "../utils/version";
import FilePreviewOverlay, { type FilePreviewHandle, type GalleryItem } from "../components/FilePreview/FilePreviewOverlay";
import { setPullOpener, setTicketOpener } from "./pullLinks";

// The review view carries an HTML parser; it loads the first time a pull request opens.
const PullView = lazy(() => import("./PullView"));
const TicketView = lazy(() => import("./TicketView"));
import { markdownComponents } from "../components/markdown";
import SessionLauncher from "../components/SessionLauncher";
import DeleteSessionDialog from "../components/DeleteSessionDialog";
import type { LauncherView } from "../types";
import RestartNote from "./RestartNote";
import DiskNote, { DiskAnnouncer, DiskFree, dismissAt, keptDismissal, noteShown } from "./DiskNote";
import OwedNote from "./OwedNote";
import SlackNote, { stoppedRoutes } from "./SlackNote";
import { RUN_IN_SESSION_EVENT, RUN_IN_SHELL_EVENT, byLane, type RunInSessionDetail, effortsOf, hubApi, type Lane, type SessionView, type TurnImages } from "./api";
import ImageStrip from "./ImageStrip";
import RunPill from "./RunPill";
import AskCard, { OPEN_ASKS_EVENT } from "./AskCard";
import { loadRunsOpen, saveRunsOpen } from "./runsOpen";
import { ImageReads } from "./imageReads";
import { loadClosedImages, saveClosedImages } from "./imageTurns";
import { TerminalManager, type ImageHover as Hover } from "./terminals";
import ImageHover from "./ImageHover";
import { useHub } from "./useHub";
import SessionRail from "./SessionRail";
import ThinBar from "./ThinBar";
import Transcript from "./Transcript";
import StatusLine from "./StatusLine";
import { isNested, listedSessions } from "./railFilter";
import { clamp, loadLayout, saveLayout, type LayoutMode, type LayoutPrefs } from "./layout";
import SessionPanel from "./SessionPanel";
import StartingOverlay from "./StartingOverlay";
import Overview from "./Overview";
import CommandPalette, { type PaletteCommand } from "./CommandPalette";
import SwitchNote from "./SwitchNote";
import { useSwitchMove } from "./useSwitchMove";
import { PLAIN_INPUT } from "../utils/plainInput";

type UpdateInfo = { latestVersion: string; releaseNotes: string; releaseUrl: string; downloadUrl: string };

function useIsDark(themeMode: ThemeMode) {
  const query = window.matchMedia("(prefers-color-scheme: dark)");
  const [systemDark, setSystemDark] = useState(query.matches);
  useEffect(() => {
    const handler = () => setSystemDark(query.matches);
    query.addEventListener("change", handler);
    return () => query.removeEventListener("change", handler);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);
  return themeMode === "dark" || (themeMode === "system" && systemDark);
}

/** Whether two string maps hold the same entries. */
function sameRecord(a: Record<string, string> | undefined, b: Record<string, string>): boolean {
  if (!a) return false;
  const keys = Object.keys(b);
  return keys.length === Object.keys(a).length && keys.every((k) => a[k] === b[k]);
}

function terminalThemeFor(session: SessionView | undefined, isDark: boolean) {
  const bg =
    session?.override_terminal_theme && session.color
      ? isDark
        ? getDarkModeAccentColor(session.color)
        : session.color
      : undefined;
  return isDark ? getDarkTheme(bg) : getLightTheme(bg);
}

const UPDATE_CHECK_INTERVAL = 24 * 60 * 60 * 1000;

export default function Hub() {
  const hub = useHub();
  const { selected } = hub;
  // Every view lists sessions by lane, keeping the user's order within each.
  const sessions = useMemo(() => byLane(hub.sessions), [hub.sessions]);
  const [overview, setOverview] = useState(false);
  const [showLibrary, setShowLibrary] = useState(false);
  const [libraryView, setLibraryView] = useState<LauncherView>("sessions");
  const [libraryKey, setLibraryKey] = useState(0);
  const [activeTabs, setActiveTabs] = useState<Record<string, string>>({});
  const [layout, setLayoutState] = useState<LayoutPrefs>(loadLayout);
  const [peek, setPeek] = useState<"rail" | "sidebar" | null>(null);
  const [runsOpen, setRunsOpen] = useState(loadRunsOpen);
  const openRuns = (open: boolean) => {
    setRunsOpen(open);
    saveRunsOpen(open);
  };
  const [layoutMenuOpen, setLayoutMenuOpen] = useState(false);
  const peekTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const [paletteOpen, setPaletteOpen] = useState(false);
  const [forkOpen, setForkOpen] = useState(false);
  const [forkTicket, setForkTicket] = useState("");
  const [forkName, setForkName] = useState("");
  const [forkProvider, setForkProvider] = useState<AgentProvider | null>(null);
  const [forkProviders, setForkProviders] = useState<AgentProvider[]>([]);
  const [forkError, setForkError] = useState<string | null>(null);
  const [forking, setForking] = useState(false);
  const [confirmClose, setConfirmClose] = useState<SessionView | null>(null);
  const [deleteTarget, setDeleteTarget] = useState<SessionView | null>(null);
  const [themeMode, setThemeMode] = useState<ThemeMode>("system");
  const isDark = useIsDark(themeMode);
  const [now, setNow] = useState(Date.now());
  const [renamingTab, setRenamingTab] = useState<string | null>(null);
  const [renameValue, setRenameValue] = useState("");

  const [appVersion, setAppVersion] = useState<string | null>(null);
  const [updateInfo, setUpdateInfo] = useState<UpdateInfo | null>(null);
  const [updateError, setUpdateError] = useState<string | null>(null);
  const [updateIsLatest, setUpdateIsLatest] = useState(false);
  const [updateInstalling, setUpdateInstalling] = useState(false);
  const [updateInstallError, setUpdateInstallError] = useState<string | null>(null);
  const [showUpdatePanel, setShowUpdatePanel] = useState(false);
  const updateLastChecked = useRef(0);

  const hostRef = useRef<HTMLDivElement>(null);
  const previewRef = useRef<FilePreviewHandle>(null);
  const [pullOpen, setPullOpen] = useState<string | null>(null);
  const pullOpenRef = useRef<string | null>(null);
  pullOpenRef.current = pullOpen;
  useEffect(() => {
    // A link into the pull request already on screen (a comment's anchor)
    // goes to the forge, which can scroll to it.
    setPullOpener((pull, link) => {
      if (link !== pull && pullOpenRef.current === pull) openUrl(link).catch(console.error);
      else setPullOpen(pull);
    });
    return () => setPullOpener(null);
  }, []);
  const closePull = useCallback(() => setPullOpen(null), []);
  const [ticketOpen, setTicketOpen] = useState<string | null>(null);
  useEffect(() => {
    setTicketOpener(setTicketOpen);
    return () => setTicketOpener(null);
  }, []);
  const closeTicket = useCallback(() => setTicketOpen(null), []);
  const previewFromPull = useCallback((path: string) => previewRef.current?.open(path, null), []);
  const galleryFromPull = useCallback((items: GalleryItem[], index: number) => previewRef.current?.openGallery(items, index), []);
  const managerRef = useRef<TerminalManager | null>(null);
  if (!managerRef.current) managerRef.current = new TerminalManager(getLightTheme());
  const manager = managerRef.current;

  const current = sessions.find((s) => s.key === selected) ?? null;
  const activeTab = (current && activeTabs[current.key]) || "main";
  const showingTerminal = !overview && !!current;

  // The images the selected session's agent showed in its latest turn that
  // showed any, read again as its transcript grows (at most every 3 seconds).
  const [imageHover, setImageHover] = useState<Hover>(null);
  const [turnImages, setTurnImages] = useState<Record<string, TurnImages | null>>({});
  const [closedImages, setClosedImages] = useState<Record<string, string>>(loadClosedImages);
  const imageReads = useRef<ImageReads | null>(null);
  if (!imageReads.current) {
    imageReads.current = new ImageReads((key) =>
      hubApi.turnImages(key).then((found) =>
        // Unchanged images stay the same object, so nothing is drawn again.
        setTurnImages((prev) => (prev[key]?.latest === found?.latest ? prev : { ...prev, [key]: found })),
      ),
    );
  }
  const imagesKey = current?.key ?? null;
  const transcriptLen = current?.status.transcript_len ?? 0;
  useEffect(() => {
    if (imagesKey) imageReads.current?.changed(imagesKey);
  }, [imagesKey, transcriptLen]);
  const closeTurnImages = (key: string, latest: string) =>
    setClosedImages((prev) => {
      // Sessions no longer in the window are dropped as the record is written.
      const open = new Set(sessions.map((s) => s.key));
      const next = Object.fromEntries(Object.entries({ ...prev, [key]: latest }).filter(([k]) => open.has(k)));
      saveClosedImages(next);
      return next;
    });
  const shownImages = current ? turnImages[current.key] : null;

  // The last line each of the selected session's runs wrote, read again
  // every 3 seconds while one of them runs.
  const [runOutputs, setRunOutputs] = useState<Record<string, Record<string, string>>>({});
  const currentRuns = current?.status.runs ?? [];
  const runsWithOutput = currentRuns.filter((r) => r.output_path);
  const outputsRunning = runsWithOutput.some((r) => r.state === "running");
  const runsSignature = runsWithOutput.map((r) => `${r.id}:${r.state}`).join(",");
  useEffect(() => {
    if (!imagesKey || !runsSignature) return;
    let live = true;
    const read = () =>
      hubApi
        .runOutputs(imagesKey)
        .then((found) =>
          setRunOutputs((prev) => (!live || sameRecord(prev[imagesKey], found) ? prev : { ...prev, [imagesKey]: found })),
        )
        .catch(console.error);
    read();
    const id = outputsRunning ? setInterval(read, 3000) : undefined;
    return () => {
      live = false;
      if (id) clearInterval(id);
    };
  }, [imagesKey, runsSignature, outputsRunning]);
  const showImageStrip =
    !!current && activeTab === "main" && !!shownImages && shownImages.images.length > 0 && closedImages[current.key] !== shownImages.latest;

  // --- Clock for relative times ---------------------------------------------
  useEffect(() => {
    const id = setInterval(() => setNow(Date.now()), 15000);
    return () => clearInterval(id);
  }, []);

  // --- Theme -----------------------------------------------------------------
  useEffect(() => {
    invoke<string>("get_theme_preference")
      .then((m) => setThemeMode(m as ThemeMode))
      .catch(() => {});
    const un = listen<string>("theme-changed", (e) => setThemeMode(e.payload as ThemeMode));
    invoke<string>("get_font_family_preference")
      .then((f) => manager.setFontFamily(f))
      .catch(() => {});
    invoke<boolean>("get_copy_on_select_preference")
      .then((on) => manager.setCopyOnSelect(on))
      .catch(() => {});
    manager.setFileOpener((path, directory) => previewRef.current?.open(path, directory));
    manager.setImageHover(setImageHover);
    return () => {
      un.then((u) => u());
    };
  }, [manager]);

  useEffect(() => {
    document.documentElement.classList.toggle("dark", isDark);
    manager.setTheme(isDark ? getDarkTheme() : getLightTheme());
    for (const s of sessions) {
      if (s.override_terminal_theme) manager.setTheme(terminalThemeFor(s, isDark), s.key);
    }
    // Session colors mark sessions (swatches, the terminal background when a
    // session opts in) instead of repainting the window's surfaces.
    for (const prop of ["--bg-terminal", "--bg-secondary", "--border-color", "--border-hover", "--scrollbar-thumb", "--scrollbar-thumb-hover"]) {
      document.documentElement.style.removeProperty(prop);
    }
    if (showingTerminal && current?.override_terminal_theme && current.color) {
      document.documentElement.style.setProperty("--bg-terminal", isDark ? getDarkModeAccentColor(current.color) : current.color);
    }
  }, [isDark, sessions, current?.color, showingTerminal, manager]);

  // --- Updates ---------------------------------------------------------------
  const checkForUpdate = useCallback(
    async (force = false) => {
      if (!appVersion) return;
      if (!force && Date.now() - updateLastChecked.current < UPDATE_CHECK_INTERVAL) return;
      // Counted before the request, so a failing check is not retried on every focus.
      updateLastChecked.current = Date.now();
      setUpdateError(null);
      try {
        const res = await fetch("https://api.github.com/repos/piekstra/twapp/releases/latest");
        if (!res.ok) {
          if (res.status === 403) return;
          throw new Error(`GitHub API returned ${res.status}`);
        }
        const data = await res.json();
        const latest = (data.tag_name as string).replace(/^v/, "");
        if (isNewerVersion(appVersion, latest)) {
          const arch = await invoke<string>("host_arch").catch(() => "aarch64");
          const asset = data.assets?.find((a: { name: string }) => a.name === `twapp-macos-${arch}.tar.gz`);
          setUpdateInfo({
            latestVersion: latest,
            releaseNotes: data.body || "No release notes available.",
            releaseUrl: data.html_url,
            downloadUrl: asset?.browser_download_url || "",
          });
        } else {
          setUpdateInfo(null);
          setUpdateIsLatest(true);
        }
      } catch (e) {
        setUpdateError(e instanceof Error ? e.message : String(e));
      }
    },
    [appVersion],
  );

  useEffect(() => {
    getVersion()
      .then((v) =>
        invoke<string | null>("get_dev_version")
          .then((dev) => setAppVersion(dev || v))
          .catch(() => setAppVersion(v)),
      )
      .catch(console.error);
  }, []);
  useEffect(() => {
    if (!appVersion) return;
    // The window stays open for days: check again when it comes to the
    // front, at most once a day, rather than on a timer while nobody looks.
    const t = setTimeout(() => checkForUpdate(), 5000);
    const onFocus = () => checkForUpdate();
    window.addEventListener("focus", onFocus);
    return () => {
      clearTimeout(t);
      window.removeEventListener("focus", onFocus);
    };
  }, [appVersion, checkForUpdate]);

  const installUpdate = async () => {
    if (!updateInfo?.downloadUrl) return;
    setUpdateInstalling(true);
    setUpdateInstallError(null);
    try {
      await invoke<string>("install_update", { downloadUrl: updateInfo.downloadUrl });
      await invoke("relaunch_app");
    } catch (e) {
      setUpdateInstallError(e instanceof Error ? e.message : String(e));
    } finally {
      setUpdateInstalling(false);
    }
  };

  // --- Selecting and showing terminals --------------------------------------
  const selectSession = useCallback(
    (key: string) => {
      setOverview(false);
      hub.select(key);
    },
    [hub],
  );

  useEffect(() => {
    if (!hub.loaded) return;
    if (!selected && sessions.length === 0) setOverview(true);
  }, [hub.loaded, selected, sessions.length]);

  // The session viewed before the current one, so a quick visit elsewhere
  // can come back (⌘[). Going back swaps the two, like a browser's last tab.
  const lastSelected = useRef<string | null>(null);
  const [previousKey, setPreviousKey] = useState<string | null>(null);
  useEffect(() => {
    if (!selected || selected === lastSelected.current) return;
    if (lastSelected.current) setPreviousKey(lastSelected.current);
    lastSelected.current = selected;
  }, [selected]);
  const previous = sessions.find((s) => s.key === previousKey && s.key !== selected) ?? null;
  const goBack = useCallback(() => {
    if (previous) selectSession(previous.key);
  }, [previous, selectSession]);

  // A move the card made: said over the terminal until it times out or the
  // user goes elsewhere.
  const focusTerminal = useCallback(() => manager.focus(), [manager]);
  const move = useSwitchMove({ selected, showingTerminal, sessions, selectSession, focus: focusTerminal, previous, goBack });

  useEffect(() => {
    const host = hostRef.current;
    if (!host) return;
    if (showingTerminal && current) {
      manager.show(current.key, activeTab, host, terminalThemeFor(current, isDark));
      hubApi.select(current.key).catch(() => {});
    } else {
      manager.hide();
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [showingTerminal, current?.key, activeTab, manager]);

  // Terminals whose session left the window.
  useEffect(() => {
    if (!hub.loaded) return;
    const keys = new Set(sessions.map((s) => s.key));
    for (const key of manager.keys()) {
      if (!keys.has(key)) manager.dispose(key);
    }
  }, [sessions, hub.loaded, manager]);

  useEffect(() => {
    const exited = listen<{ key: string; tab: string; code: number | null }>("hub:exited", (e) => {
      manager.markExited(e.payload.key, e.payload.tab);
    });
    const failed = listen<{ key: string; tab: string; error: string }>("hub:start-failed", (e) => {
      manager.markFailed(e.payload.key, e.payload.tab, e.payload.error);
    });
    const suspended = listen<string>("hub:suspended", (e) => manager.markSuspended(e.payload, "main"));
    const woken = listen<string>("hub:woken", (e) => manager.markWoken(e.payload, "main"));
    return () => {
      exited.then((u) => u());
      failed.then((u) => u());
      suspended.then((u) => u());
      woken.then((u) => u());
    };
  }, [manager]);

  useEffect(() => {
    setTimeout(() => manager.fitActive(), 60);
  }, [layout, manager]);

  // --- Actions ---------------------------------------------------------------
  // A session opened from the palette is resumed before it can be shown;
  // until then the window says so, and no terminal takes the keys typed.
  const [opening, setOpening] = useState<{ name: string; error?: string } | null>(null);
  const openingRef = useRef(false);

  // Restart Window, from the palette or the twapp menu, says on screen when
  // it could not start the new window.
  const [restartError, setRestartError] = useState<string | null>(null);
  const restartErrorTimer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const showRestartError = useCallback((e: unknown) => {
    setRestartError(e instanceof Error ? e.message : String(e));
    clearTimeout(restartErrorTimer.current);
    restartErrorTimer.current = setTimeout(() => setRestartError(null), 8000);
  }, []);
  const restartWindow = useCallback(() => {
    invoke("relaunch_app").catch((e) => {
      console.error("restart window:", e);
      showRestartError(e);
    });
  }, [showRestartError]);
  useEffect(() => {
    const un = listen<string>("hub:restart-failed", (e) => showRestartError(e.payload));
    return () => {
      un.then((u) => u());
      clearTimeout(restartErrorTimer.current);
    };
  }, [showRestartError]);
  const openDirectory = useCallback(
    async (directory: string, name?: string) => {
      openingRef.current = true;
      setOpening({ name: name || directory.split("/").pop() || directory });
      (document.activeElement as HTMLElement | null)?.blur();
      try {
        const key = await hubApi.open(directory);
        setOpening(null);
        setOverview(false);
        hub.select(key);
      } catch (e) {
        setOpening({ name: name || directory, error: String(e) });
        setTimeout(() => setOpening((o) => (o?.error ? null : o)), 8000);
      } finally {
        openingRef.current = false;
      }
    },
    [hub],
  );

  useEffect(() => {
    // Sent by a blocker's Send to session, once its message is in the input.
    const focus = () => setTimeout(() => manager.focus(), 50);
    window.addEventListener("twapp:focus-terminal", focus);
    return () => window.removeEventListener("twapp:focus-terminal", focus);
  }, [manager]);

  const [, setWaitingTick] = useState(0);
  useEffect(() => manager.onWaitingChange(() => setWaitingTick((n) => n + 1)), [manager]);

  const openLibrary = useCallback((view: LauncherView = "sessions") => {
    setLibraryView(view);
    setLibraryKey((k) => k + 1);
    setShowLibrary(true);
    setOverview(true);
  }, []);

  const newTab = useCallback(async () => {
    if (!current) return;
    const tab = await hubApi.newTab(current.key);
    setActiveTabs((prev) => ({ ...prev, [current.key]: tab }));
  }, [current]);

  // An action's command, from the For you list: a shell tab in its session
  // with the command typed in, so it runs the same whatever the harness.
  useEffect(() => {
    const run = (e: Event) => {
      const { key, command } = (e as CustomEvent<{ key: string; command: string }>).detail;
      hubApi
        .newTab(key, command)
        .then((tab) => {
          setActiveTabs((prev) => ({ ...prev, [key]: tab }));
          selectSession(key);
        })
        .catch(console.error);
    };
    window.addEventListener(RUN_IN_SHELL_EVENT, run);
    return () => window.removeEventListener(RUN_IN_SHELL_EVENT, run);
  }, [selectSession]);

  // An action's command typed into the session's own prompt as a `!`
  // command, with the session in view on its agent's tab.
  useEffect(() => {
    const run = (e: Event) => {
      const { key, command, fail, settled } = (e as CustomEvent<RunInSessionDetail>).detail;
      hubApi
        .runInSession(key, command)
        .then(() => {
          setActiveTabs((prev) => ({ ...prev, [key]: "main" }));
          selectSession(key);
          manager.focus();
        })
        .catch((err) => fail(String(err)))
        .finally(settled);
    };
    window.addEventListener(RUN_IN_SESSION_EVENT, run);
    return () => window.removeEventListener(RUN_IN_SESSION_EVENT, run);
  }, [selectSession, manager]);

  const closeTab = useCallback(
    async (tab: string) => {
      if (!current || tab === "main") return;
      manager.dispose(current.key, tab);
      await hubApi.closeTab(current.key, tab).catch(console.error);
      setActiveTabs((prev) => ({ ...prev, [current.key]: "main" }));
    },
    [current, manager],
  );

  const restart = useCallback(async () => {
    if (!current) return;
    await hubApi.closeTab(current.key, "main").catch(console.error);
    manager.reset(current.key, "main");
    const host = hostRef.current;
    setActiveTabs((prev) => ({ ...prev, [current.key]: "main" }));
    if (host) manager.show(current.key, "main", host, terminalThemeFor(current, isDark));
  }, [current, manager, isDark]);

  // Like restart, minus the start: showing the session again resumes it.
  const stopSession = useCallback(
    async (key: string) => {
      await hubApi.closeTab(key, "main");
      manager.reset(key, "main");
    },
    [manager],
  );

  const closeSession = useCallback(
    async (session: SessionView) => {
      manager.dispose(session.key);
      await hubApi.close(session.key).catch(console.error);
      setConfirmClose(null);
    },
    [manager],
  );

  useEffect(() => {
    if (!forkOpen) return;
    let cancelled = false;
    invoke<GlobalConfig>("get_global_config").then((config) => {
      if (!cancelled) setForkProviders(config.agent_providers);
    }).catch(() => {
      if (!cancelled) setForkProviders([]);
    });
    return () => { cancelled = true; };
  }, [forkOpen]);

  const resetFork = useCallback(() => {
    setForkTicket("");
    setForkName("");
    setForkProvider(null);
    setForkError(null);
  }, []);

  const openFork = useCallback(() => {
    resetFork();
    setForkOpen(true);
  }, [resetFork]);

  const closeFork = useCallback(() => {
    resetFork();
    setForkOpen(false);
  }, [resetFork]);

  const fork = async () => {
    if (!current) return;
    setForking(true);
    setForkError(null);
    try {
      await invoke<string>("fork_session", {
        directory: current.key,
        ticketKey: forkTicket.trim() || null,
        name: forkName.trim() || null,
        provider: forkProvider,
      });
      closeFork();
    } catch (e) {
      setForkError(String(e));
    } finally {
      setForking(false);
    }
  };

  const nextAttention = useCallback(() => {
    const needing = sessions.filter((s) => s.attention);
    if (needing.length === 0) return;
    const idx = needing.findIndex((s) => s.key === selected);
    selectSession(needing[(idx + 1) % needing.length].key);
  }, [sessions, selected, selectSession]);

  const setLayout = useCallback((change: (prev: LayoutPrefs) => LayoutPrefs) => {
    setLayoutState((prev) => {
      const next = change(prev);
      saveLayout(next);
      return next;
    });
  }, []);

  const toggleSidebar = useCallback(() => {
    setPeek(null);
    setLayout((l) => ({ ...l, sidebarThin: !l.sidebarThin }));
  }, [setLayout]);

  const toggleRail = useCallback(() => {
    setPeek(null);
    setLayout((l) => ({ ...l, railThin: !l.railThin }));
  }, [setLayout]);

  const setMode = useCallback(
    (mode: LayoutMode) => {
      setLayoutMenuOpen(false);
      setLayout((l) => ({ ...l, mode }));
    },
    [setLayout],
  );

  /** Peeking shows a thin sidebar in full over the terminal while hovered. */
  const peekAt = useCallback((target: "rail" | "sidebar" | null) => {
    if (peekTimer.current) clearTimeout(peekTimer.current);
    if (target) setPeek(target);
    else peekTimer.current = setTimeout(() => setPeek(null), 250);
  }, []);

  const rebuild = useCallback(() => {
    if (!current) return;
    invoke<string>("dev_reload", { directory: current.key }).catch(console.error);
  }, [current]);

  const [reading, setReading] = useState<string | null>(null);
  useEffect(() => setReading(null), [selected]);

  const commands: PaletteCommand[] = useMemo(
    () => [
      { id: "overview", label: "Overview", hint: "⌘0", run: () => { setShowLibrary(false); setOverview(true); } },
      { id: "new", label: "New session", hint: "⌘N", run: () => openLibrary("new-session") },
      { id: "new-quick", label: "New quick task", run: () => openLibrary("new-quick-task") },
      { id: "all", label: "All sessions", run: () => openLibrary("sessions") },
      ...(current
        ? [
            ...(current.provider !== "antigravity" ? [{
              id: "transcript", label: "Search saved transcript", hint: "⌘⇧F", run: () => setReading(current.key),
            }] : []),
            { id: "fork", label: `Fork ${current.name}`, hint: "⌘⇧N", run: openFork },
            { id: "restart", label: `Restart ${current.name}`, run: () => restart() },
            { id: "close", label: `Close ${current.name}`, run: () => setConfirmClose(current) },
            ...(isNested(sessions, layout.hideStoppedLanes, selected, current.key)
              ? [{ id: "ungroup", label: `Show ${current.name} on its own`, run: () => ungroup(current.key) }]
              : []),
            { id: "summarize", label: `Summarize ${current.name}`, run: () => hubApi.summarize(current.key) },
            { id: "tab", label: "New shell tab", hint: "⌘T", run: () => newTab() },
            { id: "rebuild", label: "Rebuild twapp from this session's directory", run: () => rebuild() },
          ]
        : []),
      ...(previous ? [{ id: "back", label: `Back to ${previous.name}`, hint: "⌘[", run: () => goBack() }] : []),
      { id: "next", label: "Next session that needs you", hint: "⌘J", run: () => nextAttention() },
      ...(current ? [{ id: "asks", label: "What waits on you", hint: "⌘⇧A", run: () => openAsks() }] : []),
      { id: "sidebar", label: layout.sidebarThin ? "Expand the sidebar" : "Collapse the sidebar to a thin bar", hint: "⌘\\", run: () => toggleSidebar() },
      ...(layout.mode === "split"
        ? [{ id: "rail", label: layout.railThin ? "Expand the session list" : "Collapse the session list", hint: "⌘⇧\\", run: () => toggleRail() }]
        : []),
      { id: "layout-right", label: "Layout: one sidebar on the right", run: () => setMode("right") },
      { id: "layout-left", label: "Layout: one sidebar on the left", run: () => setMode("left") },
      { id: "layout-split", label: "Layout: sessions left, details right", run: () => setMode("split") },
      { id: "import", label: "Import sessions", run: () => openLibrary("import") },
      { id: "settings", label: "Settings", hint: "⌘,", run: () => openLibrary("settings") },
      { id: "restart-window", label: "Restart the window (sessions keep running)", run: () => restartWindow() },
      ...(current ? [{ id: "delete", label: `Delete ${current.name}`, run: () => setDeleteTarget(current) }] : []),
      {
        id: "update",
        label: updateInfo ? `Update twapp to ${updateInfo.latestVersion}` : "Check for twapp updates",
        run: () => {
          setShowUpdatePanel(true);
          checkForUpdate(true);
        },
      },
    ],
    [previous, goBack, current, sessions, selected, openLibrary, restart, newTab, nextAttention, layout, toggleSidebar, toggleRail, setMode, rebuild, updateInfo, checkForUpdate, openFork, restartWindow],
  );

  /** Open the card with what waits on the user, over the session. */
  const openAsks = useCallback(() => {
    if (!current) return;
    setShowLibrary(false);
    setOverview(false);
    // Once the session shows: a hidden card cannot take the keyboard.
    setTimeout(() => window.dispatchEvent(new CustomEvent(OPEN_ASKS_EVENT)), 0);
  }, [current]);

  // --- Keyboard --------------------------------------------------------------
  const zoomRef = useRef(parseFloat(localStorage.getItem("twapp-zoom") || "1"));
  useEffect(() => {
    const applyZoom = (level: number) => {
      zoomRef.current = level;
      localStorage.setItem("twapp-zoom", String(level));
      getCurrentWebview().setZoom(level).catch(() => {});
      setTimeout(() => manager.fitActive(), 50);
    };
    if (zoomRef.current !== 1) applyZoom(zoomRef.current);

    const handler = (e: KeyboardEvent) => {
      if (!e.metaKey) return;
      if (reading !== null) {
        if (e.key.toLowerCase() === "w") {
          e.preventDefault();
          setReading(null);
        }
        return;
      }
      if (e.shiftKey && e.key.toLowerCase() === "f" && current && current.provider !== "antigravity") {
        e.preventDefault();
        setReading(current.key);
        return;
      }
      const key = e.key;
      if (/^[1-9]$/.test(key) && !e.shiftKey && !e.altKey) {
        // Numbers follow the list as shown: folded lanes are skipped.
        const folded = layout.mode === "split" || !current ? layout.collapsedLanes : layout.switcherCollapsedLanes;
        const target = listedSessions(sessions, folded, layout.hideStoppedLanes, selected)[Number(key) - 1];
        if (target) {
          e.preventDefault();
          selectSession(target.key);
        }
        return;
      }
      if (key === "0" && !e.shiftKey) {
        e.preventDefault();
        setShowLibrary(false);
        setOverview((v) => !v || !current);
        return;
      }
      if (key === ")" || (key === "0" && e.shiftKey)) {
        e.preventDefault();
        applyZoom(1);
        return;
      }
      if (key === "=" || key === "+") {
        e.preventDefault();
        applyZoom(Math.min(3, Math.round((zoomRef.current + 0.1) * 10) / 10));
        return;
      }
      if (key === "-") {
        e.preventDefault();
        applyZoom(Math.max(0.5, Math.round((zoomRef.current - 0.1) * 10) / 10));
        return;
      }
      if (key === "k") {
        e.preventDefault();
        setPaletteOpen(true);
        return;
      }
      if (key.toLowerCase() === "a" && e.shiftKey && current) {
        e.preventDefault();
        openAsks();
        return;
      }
      if (key === "j") {
        e.preventDefault();
        nextAttention();
        return;
      }
      if (key === "[" && !e.shiftKey && !e.altKey) {
        e.preventDefault();
        goBack();
        return;
      }
      if (key === "\\" || key === "|") {
        e.preventDefault();
        if (e.shiftKey && layout.mode === "split") toggleRail();
        else toggleSidebar();
        return;
      }
      if (key === "b") {
        e.preventDefault();
        toggleSidebar();
        return;
      }
      if (key === ",") {
        e.preventDefault();
        openLibrary("settings");
        return;
      }
      if (key === "n" && !e.shiftKey) {
        e.preventDefault();
        openLibrary("new-session");
        return;
      }
      if ((key === "N" || (key === "n" && e.shiftKey)) && current) {
        e.preventDefault();
        openFork();
        return;
      }
      if (key === "t" && !e.shiftKey && current && !overview) {
        e.preventDefault();
        newTab();
        return;
      }
      if (key === "w" && !e.shiftKey) {
        // Never let ⌘W close the only window: it would hide every session.
        e.preventDefault();
        if (current && activeTab !== "main") closeTab(activeTab);
        return;
      }
      if ((key === "}" || key === "{" || ((key === "]" || key === "[") && e.shiftKey)) && current) {
        e.preventDefault();
        const tabs = current.tabs.map((t) => t.tab);
        const idx = tabs.indexOf(activeTab);
        const delta = key === "}" || key === "]" ? 1 : -1;
        const next = tabs[(idx + delta + tabs.length) % tabs.length];
        setActiveTabs((prev) => ({ ...prev, [current.key]: next }));
        return;
      }
      if ((key === "ArrowUp" || key === "ArrowDown") && e.altKey && sessions.length > 0) {
        e.preventDefault();
        // Down the list as shown; hidden stopped rows are skipped: selecting one would start it.
        const rows = listedSessions(sessions, [], layout.hideStoppedLanes, selected);
        const idx = rows.findIndex((s) => s.key === selected);
        const delta = key === "ArrowDown" ? 1 : -1;
        const from = idx < 0 && delta < 0 ? 0 : idx;
        selectSession(rows[(from + delta + rows.length) % rows.length].key);
      }
    };
    document.addEventListener("keydown", handler, true);
    return () => document.removeEventListener("keydown", handler, true);
  }, [reading, sessions, selected, current, activeTab, overview, manager, selectSession, nextAttention, goBack, toggleSidebar, toggleRail, layout.mode, layout.collapsedLanes, layout.switcherCollapsedLanes, layout.hideStoppedLanes, openLibrary, newTab, closeTab, openFork, openAsks]);

  // --- Render ----------------------------------------------------------------
  const releaseNotesComponents = markdownComponents((path) => previewRef.current?.open(path, null));
  const library = (
    <SessionLauncher
      key={libraryKey}
      initialView={libraryView}
      onOpened={(key) => selectSession(key)}
      appVersion={appVersion}
      updateInfo={updateInfo}
      updateError={updateError}
      updateIsLatest={updateIsLatest}
      updateInstalling={updateInstalling}
      updateInstallError={updateInstallError}
      checkForUpdate={checkForUpdate}
      handleInstallUpdate={installUpdate}
    />
  );

  const withLane = (s: SessionView, lane: Lane): SessionView => {
    if ((s.lane ?? "background") === lane) return s;
    const at = new Date().toISOString();
    if (lane === "parked") return { ...s, lane, blocked_since: null, checked_at: null, attention: false };
    return lane === "blocked"
      ? { ...s, lane, blocked_since: at, checked_at: at, attention: s.attention && s.status.state === "needs_approval" }
      : { ...s, lane, blocked_since: null, checked_at: null };
  };
  const moveSession = (keys: string[], moved: string, lane: Lane) => {
    const lanePrev = hub.sessions.find((s) => s.key === moved)?.lane ?? "background";
    hub.setState((prev) => ({
      ...prev,
      sessions: keys
        .map((k) => prev.sessions.find((s) => s.key === k)!)
        .filter(Boolean)
        .map((s) => (s.key === moved ? withLane(s, lane) : s)),
    }));
    hubApi.reorder(keys).catch(console.error);
    if (lanePrev !== lane) hubApi.setLane(moved, lane).catch(console.error);
  };
  const ungroup = (key: string) => {
    hub.setState((prev) => ({
      ...prev,
      sessions: prev.sessions.map((s) => (s.key === key ? { ...s, started_by: null } : s)),
    }));
    hubApi.ungroup(key).catch(console.error);
  };
  const setLane = (key: string, lane: Lane) => {
    hub.setState((prev) => ({
      ...prev,
      sessions: prev.sessions.map((s) => (s.key === key ? withLane(s, lane) : s)),
    }));
    hubApi.setLane(key, lane).catch(console.error);
  };
  const toggleLane = (field: "collapsedLanes" | "switcherCollapsedLanes" | "hideStoppedLanes", lane: Lane) =>
    setLayout((l) => ({
      ...l,
      [field]: l[field].includes(lane) ? l[field].filter((x) => x !== lane) : [...l[field], lane],
    }));
  // The header's Sessions button toggles, so a second click returns to the
  // session that was showing.
  const goOverview = () => {
    setShowLibrary(false);
    setOverview((v) => !v || !current);
  };
  const needingCount = sessions.filter((s) => s.attention).length;
  const slackStopped = stoppedRoutes(hub.sessions);
  const owed = hub.sessions.filter((s) => s.not_arrived);
  // Kept here, not in the note, so it lasts while the banners unmount.
  const [diskDismissed, setDiskDismissed] = useState<"ok" | "low" | "critical" | null>(null);
  const keptDiskDismissal = keptDismissal(diskDismissed, hub.disk);
  useEffect(() => {
    if (keptDiskDismissal !== diskDismissed) setDiskDismissed(keptDiskDismissal);
  }, [keptDiskDismissal, diskDismissed]);
  const showDiskNote = noteShown(hub.disk, keptDiskDismissal);
  const split = layout.mode === "split";
  const sidebarSide: "left" | "right" = layout.mode === "left" ? "left" : "right";

  const startResize = (which: "sidebar" | "rail" | "switcher", e: React.MouseEvent, grows: 1 | -1) => {
    e.preventDefault();
    const startX = e.clientX;
    const startY = e.clientY;
    const start = layout;
    const column = (e.currentTarget as HTMLElement).parentElement;
    const height = column?.getBoundingClientRect().height ?? window.innerHeight;
    const onMove = (ev: MouseEvent) => {
      setLayout((l) => {
        if (which === "sidebar") return { ...l, sidebarWidth: clamp(start.sidebarWidth + grows * (ev.clientX - startX), 260, 640) };
        if (which === "rail") return { ...l, railWidth: clamp(start.railWidth + grows * (ev.clientX - startX), 200, 420) };
        return { ...l, switcherShare: clamp(start.switcherShare + (grows * (ev.clientY - startY)) / height, 0.15, 0.8) };
      });
    };
    const onUp = () => {
      document.removeEventListener("mousemove", onMove);
      document.removeEventListener("mouseup", onUp);
    };
    document.addEventListener("mousemove", onMove);
    document.addEventListener("mouseup", onUp);
  };

  // The compact list next to a session's details folds lanes on its own; the
  // full rail and the sidebar without details share the roomier setting.
  const laneField = (variant: "rail" | "switcher") =>
    variant === "switcher" && current && showingTerminal ? "switcherCollapsedLanes" : "collapsedLanes";
  const rail = (variant: "rail" | "switcher", onCollapse: () => void, part: "all" | "header" | "list" = "all") => (
    <SessionRail
      part={part}
      sessions={sessions}
      selected={selected}
      overviewActive={overview}
      isDark={isDark}
      now={now}
      variant={variant}
      onSelect={selectSession}
      onOverview={goOverview}
      collapsedLanes={laneField(variant) === "collapsedLanes" ? layout.collapsedLanes : layout.switcherCollapsedLanes}
      onToggleLane={(lane) => toggleLane(laneField(variant), lane)}
      hideStoppedLanes={layout.hideStoppedLanes}
      onToggleStopped={(lane) => toggleLane("hideStoppedLanes", lane)}
      onMove={moveSession}
      onSetLane={setLane}
      onNew={() => openLibrary("new-session")}
      onPalette={() => setPaletteOpen(true)}
      onCollapse={onCollapse}
      onLayout={() => setLayoutMenuOpen((v) => !v)}
      side={variant === "rail" ? "left" : sidebarSide}
      completed={hub.completed}
      onReopen={(key) => hubApi.reopenTask(key).then(() => undefined)}
      onUngroup={ungroup}
    />
  );

  const details = current && showingTerminal && (
    <SessionPanel
      key={current.key}
      session={current}
      linkedEffort={effortsOf(sessions).get(current.key) ?? null}
      knownEfforts={[...new Set(effortsOf(sessions).values())]}
      activeTab={activeTab}
      now={now}
      onPreview={(path) => previewRef.current?.open(path, current.key)}
      onRestart={restart}
      onFork={openFork}
      onCloseSession={() => setConfirmClose(current)}
      onCollapse={toggleSidebar}
      onSetLane={(lane) => setLane(current.key, lane)}
      showCollapse={split}
      runOutputs={runOutputs[current.key]}
      runsOpen={runsOpen}
      onRunsOpen={openRuns}
    />
  );

  const versionFooter = appVersion && (
    <div className="panel-footer">
      {previous && !overview && (
        <button className="footer-back" onClick={goBack} title={`Back to ${previous.name} (⌘[)`}>
          <svg width="10" height="10" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round">
            <path d="M9.5 3.5L5 8l4.5 4.5" />
          </svg>
          <span className="footer-back-name">{previous.name}</span>
          <span className="footer-back-key">⌘[</span>
        </button>
      )}
      {hub.disk && <DiskFree disk={hub.disk} />}
      <button
        className={`version-button${updateInfo ? " has-update" : ""}`}
        onClick={() => {
          setShowUpdatePanel(!showUpdatePanel);
          checkForUpdate(true);
        }}
      >
        v{appVersion}
        {updateInfo && <span className="update-dot" />}
      </button>
    </div>
  );

  /** The one sidebar of the `left` and `right` layouts: switcher above details. */
  const sidebar = (floating: boolean) => (
    <aside
      className={`sidebar-column side-${sidebarSide}${floating ? " floating" : ""}`}
      style={{ width: layout.sidebarWidth }}
      onMouseEnter={floating ? () => peekAt("sidebar") : undefined}
      onMouseLeave={floating ? () => peekAt(null) : undefined}
    >
      {!floating && (
        <div
          className={`column-resizer at-${sidebarSide === "right" ? "left" : "right"}`}
          onMouseDown={(e) => startResize("sidebar", e, sidebarSide === "right" ? -1 : 1)}
        />
      )}
      {details ? (
        <>
          {rail("switcher", toggleSidebar, "header")}
          {layout.listPosition === "top" && (
            <>
              <div className="switcher-area" style={{ height: `${layout.switcherShare * 100}%` }}>
                {rail("switcher", toggleSidebar, "list")}
              </div>
              <div className="row-resizer" onMouseDown={(e) => startResize("switcher", e, 1)} />
            </>
          )}
          <div className="details-area">{details}</div>
          {layout.listPosition === "bottom" && (
            <>
              <div className="row-resizer" onMouseDown={(e) => startResize("switcher", e, -1)} />
              <div className="switcher-area" style={{ height: `${layout.switcherShare * 100}%` }}>
                {rail("switcher", toggleSidebar, "list")}
              </div>
            </>
          )}
        </>
      ) : (
        <div className="switcher-area" style={{ height: "100%" }}>{rail("switcher", toggleSidebar)}</div>
      )}
      {versionFooter}
    </aside>
  );

  const thin = (side: "left" | "right", target: "rail" | "sidebar", expand: () => void) => (
    <ThinBar
      sessions={sessions}
      selected={overview ? null : selected}
      side={side}
      onSelect={selectSession}
      onExpand={expand}
      onPeek={(on) => peekAt(on ? target : null)}
      update={updateInfo?.latestVersion ?? null}
      onUpdate={() => setShowUpdatePanel(true)}
    />
  );

  const statusLineVisible = showingTerminal && current && layout.sidebarThin;

  return (
    <div className={`hub layout-${layout.mode}`}>
      {current && reading === current.key && current.provider !== "antigravity" && (
        <Transcript key={current.session_id} session={current} close={() => setReading(null)} />
      )}
      {split &&
        (layout.railThin ? (
          thin("left", "rail", toggleRail)
        ) : (
          <aside className="rail-column side-left" style={{ width: layout.railWidth }}>
            {rail("rail", toggleRail)}
            <div className="column-resizer at-right" onMouseDown={(e) => startResize("rail", e, 1)} />
          </aside>
        ))}
      {!split && sidebarSide === "left" && (layout.sidebarThin ? thin("left", "sidebar", toggleSidebar) : sidebar(false))}

      <main className="hub-main" tabIndex={-1}>
        <DiskAnnouncer disk={hub.disk} />
        {(restartError || opening || hub.restart || slackStopped.length > 0 || owed.length > 0 || showDiskNote) && (
          <div className="window-banners">
            {hub.restart && <RestartNote restart={hub.restart} onSelect={hub.select} />}
            {hub.disk && showDiskNote && (
              <DiskNote
                disk={hub.disk}
                onDismiss={(level) => setDiskDismissed((before) => dismissAt(before, level))}
                onCleanUp={async () => selectSession(await invoke<string>("start_disk_cleanup"))}
              />
            )}
            {owed.map((s) => <OwedNote key={s.key} session={s} onSelect={hub.select} />)}
            {slackStopped.map((r) => <SlackNote key={`${r.route} ${r.error}`} route={r} />)}
            {restartError && (
              <div className="opening-banner error" role="alert">
                Could not restart the window: {restartError}
              </div>
            )}
            {opening && (
              <div className={`opening-banner${opening.error ? " error" : ""}`} role="status">
                {opening.error ? (
                  <>Could not open {opening.name}: {opening.error}</>
                ) : (
                  <>
                    <div className="starting-spinner" />
                    Opening {opening.name}
                  </>
                )}
              </div>
            )}
          </div>
        )}
        {hub.hostError && <div className="host-error">{hub.hostError}</div>}
        {statusLineVisible && current && (
          <StatusLine
            session={current}
            needing={needingCount}
            now={now}
            onNext={nextAttention}
            onExpand={toggleSidebar}
            update={updateInfo?.latestVersion ?? null}
            onUpdate={() => setShowUpdatePanel(true)}
          />
        )}
        {overview || !current ? (
          <Overview
            returnTo={overview ? current : null}
            onReturn={() => {
              setShowLibrary(false);
              setOverview(false);
            }}
            sessions={sessions}
            isDark={isDark}
            now={now}
            onSelect={selectSession}
            onPreview={(path, key) => previewRef.current?.open(path, key)}
            onMove={moveSession}
            onStop={stopSession}
            resources={hub.resources}
            onOpenLibrary={() => openLibrary("sessions")}
            library={library}
            showLibrary={showLibrary}
            setShowLibrary={setShowLibrary}
          />
        ) : null}
        <div className="hub-terminal-area" style={{ display: showingTerminal ? "flex" : "none" }}>
          {current && current.tabs.length > 1 && (
            <div className="tab-bar">
              {current.tabs.map((t) => (
                <div
                  key={t.tab}
                  className={`tab-item${t.tab === activeTab ? " active" : ""}${t.tab === "main" ? " primary" : ""}`}
                  onClick={() => setActiveTabs((prev) => ({ ...prev, [current.key]: t.tab }))}
                  onDoubleClick={() => {
                    if (t.tab === "main") return;
                    setRenamingTab(t.tab);
                    setRenameValue(t.title);
                  }}
                >
                  {renamingTab === t.tab ? (
                    <input
                      className="tab-rename-input"
                      value={renameValue}
                      autoFocus
                      onChange={(e) => setRenameValue(e.target.value)}
                      onClick={(e) => e.stopPropagation()}
                      onBlur={() => {
                        if (renameValue.trim()) hubApi.renameTab(current.key, t.tab, renameValue.trim());
                        setRenamingTab(null);
                      }}
                      onKeyDown={(e) => {
                        if (e.key === "Enter") (e.target as HTMLInputElement).blur();
                        if (e.key === "Escape") setRenamingTab(null);
                      }}
                    />
                  ) : (
                    <span className="tab-label">{t.tab === "main" ? current.name : t.title}</span>
                  )}
                  {t.tab !== "main" && (
                    <button
                      className="tab-close"
                      onClick={(e) => {
                        e.stopPropagation();
                        closeTab(t.tab);
                      }}
                    >
                      &times;
                    </button>
                  )}
                </div>
              ))}
              <button className="tab-add" onClick={newTab} title="New tab (⌘T)">+</button>
            </div>
          )}
          <div className="hub-terminal-stack">
            <div
              className="hub-terminal-host"
              ref={hostRef}
              onPasteCapture={(event) => {
                if (!isCodexImagePaste(current?.provider, activeTab, event.clipboardData)) return;
                event.preventDefault();
                event.stopPropagation();
                manager.pasteImage();
              }}
            />
            {/* Always there, since a live region added with its words already
                in it often goes unsaid. */}
            <span className="sr-only" role="status">{move.target ? `Now in ${move.target.name}.${move.from ? " ⌘[ goes back." : ""}` : ""}</span>
            {move.moved && move.target && showingTerminal && (
              <div key={move.moved.n} className="switch-edge" style={{ borderColor: move.target.color }} aria-hidden="true" />
            )}
            {current && activeTab === "main" && (
              <RunPill
                key={current.key}
                runs={current.status.runs}
                outputs={runOutputs[current.key]}
                onLeave={() => manager.focus()}
                sectionOpen={runsOpen}
                sidebarShown={!layout.sidebarThin}
              />
            )}
            {current && (
              <AskCard
                sessions={sessions}
                check={hub.askCheck}
                viewing={showingTerminal && activeTab === "main" ? current.key : null}
                now={now}
                onSelect={move.moveFromCard}
                onPreview={(path, key) => previewRef.current?.open(path, key)}
                onLeave={() => manager.focus()}
                note={move.moved && move.target && <SwitchNote move={move.moved} to={move.target} from={move.from} onBack={move.moveBack} onDone={move.endMove} />}
              />
            )}
            {/* ptyd types the harness command into a login shell, so the
                main tab's first bytes are the shell's; it counts as started
                once the harness itself reports. */}
            {current &&
              (manager.isWaiting(current.key, activeTab) ||
                (activeTab === "main" && current.status.state === "starting")) && (
              <StartingOverlay key={`${current.key}:${activeTab}`} session={current} tab={activeTab} />
            )}
          </div>
          {showImageStrip && current && shownImages && (
            <ImageStrip
              key={current.key}
              latest={shownImages.latest}
              images={shownImages.images}
              session={current.key}
              onOpen={(items, index) => previewRef.current?.openGallery(items, index)}
              onClose={() => closeTurnImages(current.key, shownImages.latest)}
            />
          )}
        </div>
        {peek === "sidebar" && !split && layout.sidebarThin && sidebar(true)}
        {peek === "rail" && split && layout.railThin && (
          <aside
            className="rail-column side-left floating"
            style={{ width: layout.railWidth }}
            onMouseEnter={() => peekAt("rail")}
            onMouseLeave={() => peekAt(null)}
          >
            {rail("rail", toggleRail)}
          </aside>
        )}
        {peek === "sidebar" && split && layout.sidebarThin && details && (
          <aside
            className="sidebar-column side-right floating"
            style={{ width: layout.sidebarWidth }}
            onMouseEnter={() => peekAt("sidebar")}
            onMouseLeave={() => peekAt(null)}
          >
            <div className="details-area">{details}</div>
          </aside>
        )}
      </main>

      {!split && sidebarSide === "right" && (layout.sidebarThin ? thin("right", "sidebar", toggleSidebar) : sidebar(false))}
      {split &&
        (layout.sidebarThin
          ? thin("right", "sidebar", toggleSidebar)
          : details && (
              <aside className="sidebar-column side-right" style={{ width: layout.sidebarWidth }}>
                <div className="column-resizer at-left" onMouseDown={(e) => startResize("sidebar", e, -1)} />
                <div className="details-area">{details}</div>
                {versionFooter}
              </aside>
            ))}

      {layoutMenuOpen && (
        <div className="menu-overlay" onClick={() => setLayoutMenuOpen(false)}>
          <div className={`layout-menu from-${split ? "left" : sidebarSide}`} onClick={(e) => e.stopPropagation()}>
            <div className="menu-label">Layout</div>
            {([
              ["right", "Sidebar on the right", "Terminal starts at the left edge"],
              ["left", "Sidebar on the left", "Sessions and details on one side"],
              ["split", "Split", "Sessions left, details right"],
            ] as const).map(([mode, label, hint]) => (
              <button key={mode} className={`menu-item${layout.mode === mode ? " checked" : ""}`} onClick={() => setMode(mode)}>
                <span className={`layout-glyph glyph-${mode}`} />
                <span className="menu-item-text">
                  <span>{label}</span>
                  <span className="menu-item-hint">{hint}</span>
                </span>
              </button>
            ))}
            {!split && (
              <>
                <div className="menu-separator" />
                <div className="menu-label">Session list</div>
                {([
                  ["bottom", "Below the details", "The session you are in stays at the top"],
                  ["top", "Above the details", "Switch sessions from the top"],
                ] as const).map(([pos, label, hint]) => (
                  <button
                    key={pos}
                    className={`menu-item${layout.listPosition === pos ? " checked" : ""}`}
                    onClick={() => setLayout((l) => ({ ...l, listPosition: pos }))}
                  >
                    <span className="menu-item-text">
                      <span>{label}</span>
                      <span className="menu-item-hint">{hint}</span>
                    </span>
                  </button>
                ))}
              </>
            )}
            <div className="menu-separator" />
            <button className="menu-item" onClick={() => { setLayoutMenuOpen(false); toggleSidebar(); }}>
              <span className="menu-item-text">
                <span>{layout.sidebarThin ? "Expand the sidebar" : "Collapse to a thin bar"}</span>
              </span>
              <kbd>⌘\</kbd>
            </button>
          </div>
        </div>
      )}

      {showUpdatePanel && (
        <div className="config-overlay" onClick={() => setShowUpdatePanel(false)}>
          <div className="config-panel" onClick={(e) => e.stopPropagation()}>
            <div className="config-header">
              <span className="config-title">Update</span>
              <button className="config-close" onClick={() => setShowUpdatePanel(false)}>&times;</button>
            </div>
            <div className="config-body">
              <div className="update-versions">
                <div className="update-version-row">
                  <span className="update-label">Current:</span>
                  <span className="update-value">v{appVersion}</span>
                </div>
                {updateInfo && (
                  <div className="update-version-row">
                    <span className="update-label">Latest:</span>
                    <span className="update-value update-latest">v{updateInfo.latestVersion}</span>
                  </div>
                )}
              </div>
              {updateInfo ? (
                <>
                  <div className="update-notes">
                    <Markdown remarkPlugins={[remarkGfm]} components={releaseNotesComponents}>
                      {updateInfo.releaseNotes}
                    </Markdown>
                  </div>
                  <a
                    className="update-release-link"
                    href={updateInfo.releaseUrl}
                    onClick={(e) => {
                      e.preventDefault();
                      openUrl(updateInfo.releaseUrl).catch(console.error);
                    }}
                  >
                    View on GitHub
                  </a>
                  {updateInstallError && <div className="update-install-error">{updateInstallError}</div>}
                  <button className="update-install-button" onClick={installUpdate} disabled={updateInstalling || !updateInfo.downloadUrl}>
                    {updateInstalling ? "Installing..." : "Update & Restart"}
                  </button>
                  <div className="update-hint">Sessions keep running while twapp restarts.</div>
                </>
              ) : updateError ? (
                <div className="update-error-state">
                  <span className="update-error-text">Could not check for updates</span>
                  <button className="update-retry-button" onClick={() => checkForUpdate(true)}>Retry</button>
                </div>
              ) : (
                <div className="update-up-to-date">{updateIsLatest ? "Up to date" : "Checking..."}</div>
              )}
            </div>
          </div>
        </div>
      )}

      {forkOpen && current && (
        <div className="config-overlay" onClick={closeFork}>
          <div className="config-panel fork-panel" onClick={(e) => e.stopPropagation()}>
            <div className="config-header">
              <span className="config-title">Fork {current.name}</span>
              <button className="config-close" onClick={closeFork}>&times;</button>
            </div>
            <div className="config-body">
              <p className="fork-explanation">
                Starts a new session with this conversation's context. With a ticket it gets the ticket's directory;
                otherwise a sibling directory next to this one. The original session stays available.
              </p>
              <label>
                Harness
                <select
                  className="fork-input"
                  value={forkProvider ?? current.provider}
                  onChange={(e) => {
                    const provider = forkProviders.find((p) => p === e.target.value);
                    setForkProvider(provider ?? null);
                  }}
                >
                  {Array.from(new Set([current.provider, ...forkProviders])).map((provider) => (
                    <option key={provider} value={provider}>{provider}</option>
                  ))}
                </select>
              </label>
              <input
                className="fork-input"
                {...PLAIN_INPUT}
                placeholder="Ticket, e.g. ABC-123"
                value={forkTicket}
                autoFocus
                onChange={(e) => setForkTicket(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === "Enter" && !forking) fork();
                }}
              />
              <input
                className="fork-input"
                placeholder="Name, e.g. refactor auth"
                value={forkName}
                onChange={(e) => setForkName(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === "Enter" && !forking) fork();
                }}
              />
              {forkError && <div className="fork-error">{forkError}</div>}
              <div className="fork-actions">
                <button className="fork-cancel" onClick={closeFork}>Cancel</button>
                <button className="fork-submit" onClick={fork} disabled={forking}>
                  {forking ? "Forking..." : forkProvider && forkProvider !== current.provider ? "Fork and convert" : "Fork"}
                </button>
              </div>
            </div>
          </div>
        </div>
      )}

      {confirmClose && (
        <div className="config-overlay" onClick={() => setConfirmClose(null)}>
          <div className="config-panel fork-panel" onClick={(e) => e.stopPropagation()}>
            <div className="config-header">
              <span className="config-title">Close {confirmClose.name}?</span>
              <button className="config-close" onClick={() => setConfirmClose(null)}>&times;</button>
            </div>
            <div className="config-body">
              <p className="fork-explanation">
                This stops its terminals and removes it from the window. The session, its notes and its conversation
                stay on disk; open it again from All sessions or ⌘K.
              </p>
              <div className="fork-actions">
                <button
                  className="fork-cancel delete-instead"
                  onClick={() => {
                    setDeleteTarget(confirmClose);
                    setConfirmClose(null);
                  }}
                  title="Delete the session's conversation and files instead"
                >
                  Delete instead...
                </button>
                <span className="spacer" />
                <button className="fork-cancel" onClick={() => setConfirmClose(null)}>Cancel</button>
                <button className="fork-submit danger" onClick={() => closeSession(confirmClose)} autoFocus>
                  Close session
                </button>
              </div>
            </div>
          </div>
        </div>
      )}

      {deleteTarget && (
        <DeleteSessionDialog
          directory={deleteTarget.key}
          name={deleteTarget.name}
          color={deleteTarget.color}
          onClose={() => setDeleteTarget(null)}
          onDeleted={() => setDeleteTarget(null)}
          stopFirst={sessions.some((s) => s.key === deleteTarget.key) ? () => closeSession(deleteTarget) : undefined}
        />
      )}

      {paletteOpen && (
        <CommandPalette
          hosted={sessions}
          commands={commands}
          onSelect={selectSession}
          onOpen={openDirectory}
          onClose={() => {
            setPaletteOpen(false);
            setTimeout(() => {
              if (!openingRef.current) manager.focus();
            }, 0);
          }}
        />
      )}

      {pullOpen && (
        <Suspense fallback={null}>
          <PullView key={pullOpen} url={pullOpen} onClose={closePull} onPreview={previewFromPull} onGallery={galleryFromPull} />
        </Suspense>
      )}
      <FilePreviewOverlay ref={previewRef} />
      {/* After the review view and file previews, so a ticket opened from
          either shows above it while it holds Escape and Tab. */}
      {ticketOpen && (
        <Suspense fallback={null}>
          <TicketView key={ticketOpen} url={ticketOpen} onClose={closeTicket} />
        </Suspense>
      )}
      {imageHover && <ImageHover hover={imageHover} />}
    </div>
  );
}

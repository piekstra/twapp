import { useCallback, useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { hubApi, type AskCheckView, type CompletedTask, type DiskState, type HubSnapshot, type RestartReport, type SessionResources, type SessionStatus, type SessionView, type Summary } from "./api";

export interface HubState {
  sessions: SessionView[];
  selected: string | null;
  hostError: string | null;
  loaded: boolean;
  /**
   * Each session's memory and CPU, kept apart from `sessions` so the
   * ten-second refresh does not re-render everything that reads the list.
   */
  resources: Record<string, SessionResources | null>;
  /** Quick tasks archived once done, newest first. */
  completed: CompletedTask[];
  /** The last restart that stopped agents, until dismissed. */
  restart: RestartReport | null;
  /** Free disk space, once read. */
  disk: DiskState | null;
  /** The check of old asks, until its result is closed. */
  askCheck: AskCheckView | null;
}

/**
 * Live view of the window's sessions. The backend owns the registry; this hook
 * keeps a copy current from its events and refetches the snapshot when the
 * set of sessions or their metadata changes.
 */
export function useHub() {
  const [state, setState] = useState<HubState>({
    sessions: [],
    selected: null,
    hostError: null,
    loaded: false,
    resources: {},
    completed: [],
    restart: null,
    disk: null,
    askCheck: null,
  });
  const refetching = useRef(false);
  const pendingRefetch = useRef(false);

  const refresh = useCallback(async () => {
    if (refetching.current) {
      pendingRefetch.current = true;
      return;
    }
    refetching.current = true;
    try {
      const snap: HubSnapshot = await hubApi.snapshot();
      setState((prev) => {
        const keep =
          prev.loaded && prev.selected && snap.sessions.some((s) => s.key === prev.selected);
        return {
          sessions: snap.sessions,
          selected: keep ? prev.selected : snap.selected,
          hostError: snap.host_error,
          loaded: true,
          resources: Object.fromEntries(snap.sessions.map((s) => [s.key, s.resources ?? null])),
          completed: snap.completed ?? [],
          restart: snap.restart ?? null,
          disk: snap.disk ?? null,
          askCheck: snap.ask_check ?? null,
        };
      });
    } catch (error) {
      setState((prev) => ({ ...prev, hostError: String(error), loaded: true }));
    } finally {
      refetching.current = false;
      if (pendingRefetch.current) {
        pendingRefetch.current = false;
        refresh();
      }
    }
  }, []);

  useEffect(() => {
    refresh();
    const unlisteners = [
      listen("hub:changed", () => refresh()),
      listen("session-provider-updated", () => refresh()),
      listen<{ key: string; status: SessionStatus; attention: boolean }>("hub:status", (e) => {
        const { key, status, attention } = e.payload;
        setState((prev) => ({
          ...prev,
          sessions: prev.sessions.map((s) => (s.key === key ? { ...s, status, attention } : s)),
        }));
      }),
      listen<Record<string, SessionResources | null>>("hub:resources", (e) => {
        setState((prev) => ({ ...prev, resources: { ...prev.resources, ...e.payload } }));
      }),
      listen<{ key: string; summary: Summary; name_suggestion: string | null }>("hub:summary", (e) => {
        const { key, summary, name_suggestion } = e.payload;
        setState((prev) => ({
          ...prev,
          sessions: prev.sessions.map((s) => (s.key === key ? { ...s, summary, name_suggestion } : s)),
        }));
      }),
      listen<string>("hub:select", (e) => {
        setState((prev) => ({ ...prev, selected: e.payload }));
        refresh();
      }),
    ];
    return () => {
      unlisteners.forEach((p) => p.then((u) => u()));
    };
  }, [refresh]);

  const select = useCallback((key: string | null) => {
    setState((prev) => ({ ...prev, selected: key }));
    if (key) hubApi.select(key).catch(console.error);
  }, []);

  return { ...state, refresh, select, setState };
}

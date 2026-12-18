import { useEffect, useLayoutEffect, useRef, useState, type KeyboardEvent } from "react";

export interface PanelMenuItem {
  label: string;
  title?: string;
  kbd?: string;
  danger?: boolean;
  /** Starts a group of its own, after a separator. */
  separated?: boolean;
  onSelect: () => void;
}

/** The session panel's ⋯ button and the menu of session actions it opens. */
export default function PanelMenu({ items }: { items: PanelMenuItem[] }) {
  const [open, setOpen] = useState(false);
  const button = useRef<HTMLButtonElement>(null);
  const menu = useRef<HTMLDivElement>(null);

  const close = (refocus: boolean) => {
    setOpen(false);
    if (refocus) button.current?.focus();
  };

  useEffect(() => {
    if (!open) return;
    const onDown = (e: MouseEvent) => {
      const target = e.target as Node;
      if (!menu.current?.contains(target) && !button.current?.contains(target)) setOpen(false);
    };
    const onBlur = () => setOpen(false);
    window.addEventListener("mousedown", onDown);
    window.addEventListener("blur", onBlur);
    return () => {
      window.removeEventListener("mousedown", onDown);
      window.removeEventListener("blur", onBlur);
    };
  }, [open]);

  // Under the button, right edges aligned, kept inside the window.
  useLayoutEffect(() => {
    const el = menu.current;
    const anchor = button.current?.getBoundingClientRect();
    if (!el || !anchor) return;
    const box = el.getBoundingClientRect();
    el.style.left = `${Math.max(4, Math.min(anchor.right - box.width, window.innerWidth - box.width - 4))}px`;
    el.style.top = `${Math.max(4, Math.min(anchor.bottom + 4, window.innerHeight - box.height - 4))}px`;
    el.querySelector<HTMLButtonElement>("[role=menuitem]")?.focus();
  }, [open]);

  const onMenuKey = (e: KeyboardEvent<HTMLDivElement>) => {
    const entries = [...(menu.current?.querySelectorAll<HTMLButtonElement>("[role=menuitem]") ?? [])];
    const at = entries.indexOf(document.activeElement as HTMLButtonElement);
    const move = (to: number) => entries[(to + entries.length) % entries.length]?.focus();
    if (e.key === "ArrowDown") move(at + 1);
    else if (e.key === "ArrowUp") move(at - 1);
    else if (e.key === "Home") move(0);
    else if (e.key === "End") move(entries.length - 1);
    else if (e.key === "Escape") close(true);
    else if (e.key === "Tab") close(false);
    else return;
    if (e.key !== "Tab") e.preventDefault();
    e.stopPropagation();
  };

  return (
    <>
      <button
        ref={button}
        className="icon-button"
        aria-label="Session actions"
        aria-haspopup="menu"
        aria-expanded={open}
        title="Restart, fork, history, close"
        onClick={() => setOpen((v) => !v)}
        onKeyDown={(e) => {
          if (e.key === "ArrowDown" && !open) {
            e.preventDefault();
            setOpen(true);
          }
        }}
      >
        <svg width="14" height="14" viewBox="0 0 16 16" fill="currentColor" aria-hidden="true">
          <circle cx="3.5" cy="8" r="1.3" />
          <circle cx="8" cy="8" r="1.3" />
          <circle cx="12.5" cy="8" r="1.3" />
        </svg>
      </button>
      {open && (
        <div ref={menu} className="context-menu panel-menu" role="menu" aria-label="Session actions" onKeyDown={onMenuKey}>
          {items.map((item) => (
            <div key={item.label} role="none">
              {item.separated && <div className="menu-separator" role="separator" />}
              <button
                role="menuitem"
                className={`menu-item${item.danger ? " danger" : ""}`}
                title={item.title}
                onClick={() => {
                  close(false);
                  item.onSelect();
                }}
              >
                <span className="menu-item-text">
                  <span>{item.label}</span>
                </span>
                {item.kbd && <kbd>{item.kbd}</kbd>}
              </button>
            </div>
          ))}
        </div>
      )}
    </>
  );
}

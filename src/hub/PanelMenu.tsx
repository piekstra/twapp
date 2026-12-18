import { useEffect, useLayoutEffect, useRef, useState, type KeyboardEvent } from "react";
import { placeMenu, wrapIndex } from "./menuPlace";

export interface PanelMenuItem {
  label: string;
  title?: string;
  kbd?: string;
  /** The shortcut in `aria-keyshortcuts` form, such as "Meta+Shift+N". */
  keys?: string;
  danger?: boolean;
  /** Starts a group of its own, after a separator. */
  separated?: boolean;
  onSelect: () => void;
}

/** A ⋯ button and the menu of actions it opens, named `label` for assistive tech. */
export default function PanelMenu({ label, items }: { label: string; items: PanelMenuItem[] }) {
  const [open, setOpen] = useState(false);
  const button = useRef<HTMLButtonElement>(null);
  const menu = useRef<HTMLDivElement>(null);

  const close = (refocus: boolean) => {
    setOpen(false);
    if (refocus) button.current?.focus();
  };

  // Under the button, right edges aligned, kept inside the window.
  const place = () => {
    const el = menu.current;
    const anchor = button.current?.getBoundingClientRect();
    if (!el || !anchor) return;
    const box = el.getBoundingClientRect();
    const { left, top } = placeMenu({ x: anchor.right - box.width, y: anchor.bottom + 4 }, box, { width: window.innerWidth, height: window.innerHeight });
    el.style.left = `${left}px`;
    el.style.top = `${top}px`;
  };

  useLayoutEffect(() => {
    if (!open) return;
    place();
    menu.current?.querySelector<HTMLButtonElement>("[role=menuitem]")?.focus({ preventScroll: true });
  }, [open]);

  useEffect(() => {
    if (!open) return;
    const onDown = (e: MouseEvent) => {
      const target = e.target as Node;
      if (!menu.current?.contains(target) && !button.current?.contains(target)) setOpen(false);
    };
    const onBlur = () => {
      if (menu.current?.contains(document.activeElement)) button.current?.focus({ preventScroll: true });
      setOpen(false);
    };
    // The menu is fixed; it follows its button when the panel scrolls or the window resizes.
    window.addEventListener("mousedown", onDown);
    window.addEventListener("blur", onBlur);
    window.addEventListener("resize", place);
    window.addEventListener("scroll", place, true);
    return () => {
      window.removeEventListener("mousedown", onDown);
      window.removeEventListener("blur", onBlur);
      window.removeEventListener("resize", place);
      window.removeEventListener("scroll", place, true);
    };
  }, [open]);

  const onMenuKey = (e: KeyboardEvent<HTMLDivElement>) => {
    const entries = [...(menu.current?.querySelectorAll<HTMLButtonElement>("[role=menuitem]") ?? [])];
    const at = entries.indexOf(document.activeElement as HTMLButtonElement);
    const focus = (i: number) => entries[i]?.focus();
    if (e.key === "ArrowDown") focus(wrapIndex(at, 1, entries.length));
    else if (e.key === "ArrowUp") focus(wrapIndex(at, -1, entries.length));
    else if (e.key === "Home") focus(0);
    else if (e.key === "End") focus(entries.length - 1);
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
        aria-label={label}
        aria-haspopup="menu"
        aria-expanded={open}
        title={items.map((i) => i.label).join(", ")}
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
        <div ref={menu} className="context-menu panel-menu" role="menu" aria-label={label} onKeyDown={onMenuKey}>
          {items.map((item) => (
            <div key={item.label} role="none">
              {item.separated && <div className="menu-separator" role="separator" />}
              <button
                role="menuitem"
                aria-keyshortcuts={item.keys}
                className={`menu-item${item.danger ? " danger" : ""}`}
                title={item.title}
                onClick={() => {
                  // Back on the button, unless the action moves focus itself (a dialog, or Close removing the panel).
                  close(true);
                  item.onSelect();
                }}
              >
                <span className="menu-item-text">
                  <span>{item.label}</span>
                </span>
                {item.kbd && <kbd aria-hidden="true">{item.kbd}</kbd>}
              </button>
            </div>
          ))}
        </div>
      )}
    </>
  );
}

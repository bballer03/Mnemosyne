import { useLayoutEffect, useRef, type KeyboardEvent, type ReactNode } from "react";

export type At = { x: number; y: number };

type Props = {
  at: At;
  label: string;
  onClose: () => void;
  /** The `menuitem` buttons. */
  children: ReactNode;
};

/** A menu at a point of the window, moved in with the arrow keys. */
export function Menu({ at, label, onClose, children }: Props) {
  const menu = useRef<HTMLDivElement>(null);
  const items = () => [...menu.current!.querySelectorAll<HTMLElement>('[role="menuitem"]:enabled')];

  // Kept inside the window, with the focus, which goes back when it closes.
  useLayoutEffect(() => {
    const box = menu.current!;
    const { width, height } = box.getBoundingClientRect();
    box.style.left = `${Math.max(0, Math.min(at.x, window.innerWidth - width - 4))}px`;
    box.style.top = `${Math.max(0, Math.min(at.y, window.innerHeight - height - 4))}px`;
    const before = document.activeElement as HTMLElement | null;
    (items()[0] ?? box).focus();
    return () => before?.focus();
  }, [at]);

  useLayoutEffect(() => {
    function outside(event: Event) {
      if (!menu.current?.contains(event.target as Node)) onClose();
    }
    window.addEventListener("pointerdown", outside);
    window.addEventListener("resize", onClose);
    return () => {
      window.removeEventListener("pointerdown", outside);
      window.removeEventListener("resize", onClose);
    };
  }, [onClose]);

  function move(event: KeyboardEvent) {
    const all = items();
    const now = all.indexOf(document.activeElement as HTMLElement);
    let next: number;
    if (event.key === "ArrowDown") next = (now + 1) % all.length;
    else if (event.key === "ArrowUp") next = (Math.max(now, 0) - 1 + all.length) % all.length;
    else if (event.key === "Home") next = 0;
    else if (event.key === "End") next = all.length - 1;
    else {
      if (event.key === "Tab") onClose();
      return;
    }
    event.preventDefault();
    all[next]?.focus();
  }

  return (
    <div
      ref={menu}
      className="wb-menu"
      role="menu"
      aria-label={label}
      tabIndex={-1}
      onKeyDown={move}
      onContextMenu={(event) => event.preventDefault()}
    >
      {children}
    </div>
  );
}

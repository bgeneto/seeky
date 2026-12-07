import {
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type KeyboardEvent as ReactKeyboardEvent,
} from "react";
import { Icon, type IconName } from "./Icon.tsx";
import {
  clampMenuPosition,
  nextMenuIndex,
  type MenuNavigationKey,
  type MenuPoint,
} from "../search/contextMenu.ts";

export type ContextMenuItem<T extends string = string> = {
  kind: "item";
  id: T;
  label: string;
  icon: IconName;
};

export type ContextMenuEntry<T extends string = string> =
  ContextMenuItem<T> | { kind: "separator" };

export type ContextMenuProps<T extends string = string> = {
  x: number;
  y: number;
  ariaLabel: string;
  entries: readonly ContextMenuEntry<T>[];
  onSelect: (id: T) => void;
  onClose: () => void;
};

const NAV_KEYS = new Set<string>(["ArrowDown", "ArrowUp", "Home", "End"]);

export function ContextMenu<T extends string>({
  x,
  y,
  ariaLabel,
  entries,
  onSelect,
  onClose,
}: ContextMenuProps<T>) {
  const menuRef = useRef<HTMLDivElement>(null);
  const itemRefs = useRef<Array<HTMLButtonElement | null>>([]);
  const [position, setPosition] = useState<MenuPoint>({ x, y });
  const [activeIndex, setActiveIndex] = useState<number>(-1);

  const actionableItems = entries.filter(
    (entry): entry is ContextMenuItem<T> => entry.kind === "item",
  );

  useLayoutEffect(() => {
    const node = menuRef.current;
    if (!node) return;
    const rect = node.getBoundingClientRect();
    setPosition(
      clampMenuPosition(
        { x, y },
        { width: rect.width || 200, height: rect.height || 220 },
        { width: window.innerWidth, height: window.innerHeight },
      ),
    );
  }, [x, y, entries.length]);

  useEffect(() => {
    menuRef.current?.focus({ preventScroll: true });
  }, []);

  useEffect(() => {
    function handlePointerDown(event: MouseEvent) {
      if (
        menuRef.current &&
        event.target instanceof Node &&
        !menuRef.current.contains(event.target)
      ) {
        onClose();
      }
    }
    function handleDismiss() {
      onClose();
    }
    window.addEventListener("mousedown", handlePointerDown, true);
    window.addEventListener("blur", handleDismiss);
    window.addEventListener("resize", handleDismiss);
    window.addEventListener("scroll", handleDismiss, true);
    return () => {
      window.removeEventListener("mousedown", handlePointerDown, true);
      window.removeEventListener("blur", handleDismiss);
      window.removeEventListener("resize", handleDismiss);
      window.removeEventListener("scroll", handleDismiss, true);
    };
  }, [onClose]);

  function focusIndex(index: number) {
    setActiveIndex(index);
    if (index >= 0) {
      itemRefs.current[index]?.focus({ preventScroll: true });
    }
  }

  function handleKeyDown(event: ReactKeyboardEvent<HTMLDivElement>) {
    if (event.key === "Escape" || event.key === "Tab") {
      event.preventDefault();
      event.stopPropagation();
      onClose();
      return;
    }
    if (NAV_KEYS.has(event.key)) {
      event.preventDefault();
      event.stopPropagation();
      const next = nextMenuIndex(
        activeIndex,
        actionableItems.length,
        event.key as MenuNavigationKey,
      );
      focusIndex(next);
      return;
    }
    if (event.key === "Enter" || event.key === " ") {
      if (activeIndex >= 0 && activeIndex < actionableItems.length) {
        event.preventDefault();
        event.stopPropagation();
        const chosen = actionableItems[activeIndex];
        onClose();
        onSelect(chosen.id);
      }
    }
  }

  let itemCursor = 0;

  return (
    <div
      ref={menuRef}
      className="context-menu"
      role="menu"
      aria-label={ariaLabel}
      tabIndex={-1}
      style={{ left: `${position.x}px`, top: `${position.y}px` }}
      onKeyDown={handleKeyDown}
      onContextMenu={(event) => event.preventDefault()}
    >
      {entries.map((entry, entryIndex) => {
        if (entry.kind === "separator") {
          return (
            <div
              key={`sep-${entryIndex}`}
              className="context-menu-separator"
              role="separator"
            />
          );
        }
        const index = itemCursor++;
        return (
          <button
            key={entry.id}
            ref={(node) => {
              itemRefs.current[index] = node;
            }}
            type="button"
            role="menuitem"
            tabIndex={-1}
            className={
              activeIndex === index
                ? "context-menu-item active"
                : "context-menu-item"
            }
            onMouseEnter={() => setActiveIndex(index)}
            onClick={() => {
              onClose();
              onSelect(entry.id);
            }}
          >
            <Icon name={entry.icon} />
            <span>{entry.label}</span>
          </button>
        );
      })}
    </div>
  );
}

import { useEffect, useId, useRef, useState } from "react";
import { Icon } from "../../components/Icon";
import { useTranslation } from "../../lib/i18n";
import type { NewBookKind } from "./NewBookDialog";

const ITEMS = [
  {
    kind: "own",
    icon: "edit",
    label: "Own book",
    detail: "Write your own book.",
  },
  {
    kind: "translate",
    icon: "languages",
    label: "To Translate Book",
    detail: "Add the original text yourself, then translate it.",
  },
] as const;

/** The “New book” button and its choice of book to create. */
export function NewBookMenu({
  disabled,
  onChoose,
}: {
  disabled: boolean;
  onChoose: (kind: NewBookKind) => void;
}) {
  const { t } = useTranslation();
  const [open, setOpen] = useState(false);
  const root = useRef<HTMLFieldSetElement>(null);
  const trigger = useRef<HTMLButtonElement>(null);
  const menu = useRef<HTMLDivElement>(null);
  const initialItem = useRef(0);
  const menuId = useId();

  useEffect(() => {
    if (!open) return;
    menu.current
      ?.querySelectorAll<HTMLButtonElement>('[role="menuitem"]')
      [initialItem.current]?.focus();
    const outside = (event: PointerEvent) => {
      if (event.target instanceof Node && !root.current?.contains(event.target))
        setOpen(false);
    };
    document.addEventListener("pointerdown", outside);
    return () => document.removeEventListener("pointerdown", outside);
  }, [open]);

  function close() {
    setOpen(false);
    trigger.current?.focus();
  }

  return (
    <fieldset
      aria-label={t("New book")}
      className="new-book-menu"
      ref={root}
      onBlur={(event) => {
        if (!event.currentTarget.contains(event.relatedTarget as Node | null))
          setOpen(false);
      }}
    >
      <button
        ref={trigger}
        type="button"
        className="btn"
        aria-haspopup="menu"
        aria-expanded={open}
        aria-controls={open ? menuId : undefined}
        disabled={disabled}
        onClick={() => {
          initialItem.current = 0;
          setOpen(!open);
        }}
        onKeyDown={(event) => {
          if (event.key === "ArrowDown" || event.key === "ArrowUp") {
            event.preventDefault();
            initialItem.current = event.key === "ArrowUp" ? ITEMS.length - 1 : 0;
            setOpen(true);
          }
        }}
      >
        <Icon name="edit" /> {t("New book")}
        <Icon name="chevronDown" size={16} />
      </button>
      {open ? (
        <div
          ref={menu}
          id={menuId}
          className="new-book-menu__popover"
          role="menu"
          aria-label={t("New book")}
          onKeyDown={(event) => {
            const items = Array.from(
              event.currentTarget.querySelectorAll<HTMLButtonElement>(
                '[role="menuitem"]',
              ),
            );
            const index = items.indexOf(document.activeElement as HTMLButtonElement);
            if (event.key === "Escape") {
              event.preventDefault();
              event.stopPropagation();
              close();
            } else if (event.key === "Tab") {
              setOpen(false);
            } else if (["ArrowDown", "ArrowUp", "Home", "End"].includes(event.key)) {
              event.preventDefault();
              const next =
                event.key === "Home"
                  ? 0
                  : event.key === "End"
                    ? items.length - 1
                    : (index + (event.key === "ArrowDown" ? 1 : -1) + items.length) %
                      items.length;
              items[next]?.focus();
            }
          }}
        >
          {ITEMS.map((item) => (
            <button
              key={item.kind}
              type="button"
              role="menuitem"
              tabIndex={-1}
              className="new-book-menu__item"
              onClick={() => {
                // Focus returns here when the dialog is dismissed.
                close();
                onChoose(item.kind);
              }}
            >
              <Icon name={item.icon} />
              <span>
                <strong>{t(item.label)}</strong>
                <small>{t(item.detail)}</small>
              </span>
            </button>
          ))}
        </div>
      ) : null}
    </fieldset>
  );
}

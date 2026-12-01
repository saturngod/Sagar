import { type ReactNode, useEffect, useRef } from "react";
import { useTranslation } from "../lib/i18n";
import { Icon } from "./Icon";

/**
 * Modal shell shared by small form dialogs: X close button, Escape to
 * dismiss (unless busy), focus trap, and focus restored to the trigger.
 */
export function FormDialog({
  title,
  titleId,
  busy = false,
  role = "dialog",
  onClose,
  children,
}: {
  title: ReactNode;
  titleId: string;
  busy?: boolean;
  role?: "dialog" | "alertdialog";
  onClose: () => void;
  children: ReactNode;
}) {
  const { t } = useTranslation();
  const dialogRef = useRef<HTMLDivElement | null>(null);
  const busyRef = useRef(busy);
  busyRef.current = busy;
  const closeRef = useRef(onClose);
  closeRef.current = onClose;

  useEffect(() => {
    const previous = document.activeElement as HTMLElement | null;
    const first = dialogRef.current?.querySelector<HTMLElement>(
      "[data-autofocus], input:not(:disabled)",
    );
    (first ?? dialogRef.current)?.focus();
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        if (
          event.target instanceof Element &&
          event.target.matches('[role="combobox"][aria-expanded="true"]')
        )
          return;
        event.stopPropagation();
        if (!busyRef.current) closeRef.current();
      } else if (event.key === "Tab") {
        const controls = Array.from(
          dialogRef.current?.querySelectorAll<HTMLElement>(
            'button:not(:disabled), input:not(:disabled), select:not(:disabled), textarea:not(:disabled), [tabindex="0"]',
          ) ?? [],
        );
        const firstControl = controls[0];
        const lastControl = controls[controls.length - 1];
        if (
          event.shiftKey &&
          (document.activeElement === firstControl ||
            document.activeElement === dialogRef.current)
        ) {
          event.preventDefault();
          lastControl?.focus();
        } else if (!event.shiftKey && document.activeElement === lastControl) {
          event.preventDefault();
          firstControl?.focus();
        }
      }
    };
    window.addEventListener("keydown", onKeyDown, true);
    return () => {
      window.removeEventListener("keydown", onKeyDown, true);
      if (previous?.isConnected) previous.focus();
    };
  }, []);

  const body = (
    <>
      <div className="panel__header">
        <h2 className="panel__heading" id={titleId}>
          {title}
        </h2>
        <button
          type="button"
          className="icon-button"
          aria-label={t("Close")}
          title={t("Close")}
          disabled={busy}
          onClick={onClose}
        >
          <Icon name="close" />
        </button>
      </div>
      {children}
    </>
  );
  return (
    <div className="dialog-backdrop">
      {role === "alertdialog" ? (
        <div
          className="dialog dialog--narrow"
          role="alertdialog"
          aria-modal="true"
          aria-labelledby={titleId}
          tabIndex={-1}
          ref={dialogRef}
        >
          {body}
        </div>
      ) : (
        <div
          className="dialog dialog--narrow"
          role="dialog"
          aria-modal="true"
          aria-labelledby={titleId}
          tabIndex={-1}
          ref={dialogRef}
        >
          {body}
        </div>
      )}
    </div>
  );
}

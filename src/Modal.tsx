import { useEffect, useRef, type ReactNode } from "react";

interface Props {
  label: string;
  open: boolean;
  onClose: () => void;
  children: ReactNode;
}

/** A dialog over the window. Its content stays mounted while closed, so work under way is not lost. */
export function Modal({ label, open, onClose, children }: Props) {
  const ref = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    const dialog = ref.current;
    if (!dialog) return;
    if (open && !dialog.open) dialog.showModal();
    if (!open && dialog.open) dialog.close();
  }, [open]);
  return (
    <dialog ref={ref} className="modal" aria-label={label} onClose={onClose}>
      {children}
      <button type="button" className="ghost modal-close" onClick={onClose}>
        Закрыть
      </button>
    </dialog>
  );
}

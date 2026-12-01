import type { ReactNode } from "react";

interface Props {
  side: "left" | "right";
  label: string;
  open: boolean;
  onToggle: () => void;
  children: ReactNode;
}

/** A side panel that slides in from its edge. It stays mounted while closed, so drafts survive. */
export function Drawer({ side, label, open, onToggle, children }: Props) {
  return (
    <div className={`drawer ${side}${open ? " open" : ""}`}>
      <button type="button" className="drawer-handle" aria-expanded={open} onClick={onToggle}>
        <svg width="12" height="12" viewBox="0 0 12 12" aria-hidden="true">
          <path d="M8 2L4 6l4 4" fill="none" stroke="currentColor" strokeWidth="1.8" />
        </svg>
        <span>{label}</span>
      </button>
      <div className="drawer-clip">
        <div className="drawer-body">{children}</div>
      </div>
    </div>
  );
}

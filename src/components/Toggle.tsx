interface ToggleProps {
  running: boolean;
  busy: boolean;
  onToggle: () => void;
  variant?: "default" | "sidebar";
}

export default function Toggle({
  running,
  busy,
  onToggle,
  variant = "default",
}: ToggleProps) {
  return (
    <div className={`toggle-row toggle-row-${variant}`}>
      <button
        type="button"
        role="switch"
        aria-checked={running}
        aria-label="Proxy power"
        className={`toggle toggle-${variant}${running ? " toggle-on" : ""}`}
        disabled={busy}
        onClick={onToggle}
      >
        <span className="toggle-track" aria-hidden="true">
          <span className="toggle-thumb" />
        </span>
        <span className="toggle-label">{running ? "ON" : "OFF"}</span>
      </button>
    </div>
  );
}

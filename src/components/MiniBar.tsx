import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { GripVertical } from "lucide-react";
import type { ProviderSnapshot, UsageDashboardPayload } from "../types";
import { getSeverityColor } from "../lib/format";
import {
  getUsageSnapshot,
  isTauri,
  listenUsageUpdates,
  resizeMinibar,
  saveMinibarPosition,
  startWindowDragging,
  togglePopover,
} from "../lib/tauri";

function formatShortPct(val: number | null | undefined): string {
  if (val == null) return "--";
  return `${Math.round(val)}%`;
}

export function MiniBar() {
  const [payload, setPayload] = useState<UsageDashboardPayload | null>(null);
  const shellRef = useRef<HTMLDivElement | null>(null);
  const lastSizeRef = useRef<number>(0);

  useEffect(() => {
    if (!isTauri()) return;
    let active = true;
    getUsageSnapshot()
      .then((data) => {
        if (active) setPayload(data);
      })
      .catch(() => {});

    let unlisten: (() => void) | null = null;
    listenUsageUpdates((data) => {
      if (active) setPayload(data);
    }).then((fn) => {
      unlisten = fn;
    });

    return () => {
      active = false;
      unlisten?.();
    };
  }, []);

  const pinned: ProviderSnapshot[] = (payload?.providers ?? []).filter(
    (p) => p.pinned_in_minibar,
  );
  const visibleItems =
    pinned.length > 0 ? pinned : (payload?.providers ?? []).slice(0, 3);
  const pinSignature = visibleItems.map((p) => p.id).join(",");

  useLayoutEffect(() => {
    if (!isTauri() || !shellRef.current) return;
    const rect = shellRef.current.getBoundingClientRect();
    const targetWidth = Math.ceil(rect.width + 6);
    if (targetWidth > 40 && Math.abs(targetWidth - lastSizeRef.current) >= 2) {
      lastSizeRef.current = targetWidth;
      resizeMinibar(targetWidth, 42).catch(() => {});
    }
  }, [pinSignature, visibleItems.length]);

  const handleDragStart = async (e: React.MouseEvent) => {
    e.preventDefault();
    try {
      await startWindowDragging();
      await saveMinibarPosition();
    } catch {
      // ignore
    }
  };

  return (
    <div
      ref={shellRef}
      className="minibar-shell"
      title="クリックで詳細を表示 / 左端をドラッグして移動"
    >
      <div
        className="minibar-drag"
        onMouseDown={handleDragStart}
        title="ドラッグして位置を移動"
      >
        <GripVertical size={12} />
      </div>

      {visibleItems.length === 0 ? (
        <button
          type="button"
          className="minibar-chip"
          onClick={() => togglePopover().catch(() => {})}
        >
          <span className="minibar-code">TokenBar</span>
        </button>
      ) : (
        visibleItems.map((p) => {
          const p5 = p.five_hour?.used_percent ?? null;
          const p7 = p.weekly?.used_percent ?? null;
          const c5 = getSeverityColor(p5, p.accent_color);
          const c7 = getSeverityColor(p7, p.accent_color);

          return (
            <button
              key={p.id}
              type="button"
              className="minibar-chip"
              onClick={() => togglePopover().catch(() => {})}
              title={`${p.name}\n5時間枠: ${formatShortPct(p5)}\n1週間枠: ${formatShortPct(p7)}`}
            >
              <span
                className="minibar-dot"
                style={{
                  backgroundColor: p.accent_color,
                  boxShadow: `0 0 6px ${p.accent_color}88`,
                }}
              />
              <span className="minibar-code">{p.short_name}</span>
              <div className="minibar-metrics">
                <div className="minibar-metric-row">
                  <span className="minibar-metric-label">5h</span>
                  <span
                    className="minibar-metric-val"
                    style={{ color: p5 != null && p5 >= 70 ? c5 : undefined }}
                  >
                    {formatShortPct(p5)}
                  </span>
                </div>
                <div className="minibar-metric-row">
                  <span className="minibar-metric-label">7d</span>
                  <span
                    className="minibar-metric-val"
                    style={{ color: p7 != null && p7 >= 70 ? c7 : undefined }}
                  >
                    {formatShortPct(p7)}
                  </span>
                </div>
              </div>
              <div className="minibar-dual-bars">
                <div className="minibar-bar-track">
                  <div
                    className="minibar-bar-fill"
                    style={{
                      width: `${Math.min(100, Math.max(0, p5 ?? 0))}%`,
                      backgroundColor: c5,
                    }}
                  />
                </div>
                <div className="minibar-bar-track">
                  <div
                    className="minibar-bar-fill"
                    style={{
                      width: `${Math.min(100, Math.max(0, p7 ?? 0))}%`,
                      backgroundColor: c7,
                    }}
                  />
                </div>
              </div>
            </button>
          );
        })
      )}
    </div>
  );
}

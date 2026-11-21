import type { QuotaWindow } from "../types";

export function formatTokens(n: number): string {
  if (!Number.isFinite(n) || n <= 0) return "0";
  if (n >= 1_000_000_000) return `${(n / 1_000_000_000).toFixed(2)}B`;
  if (n >= 1_000_000) return `${(n / 1_000_000).toFixed(2)}M`;
  if (n >= 10_000) return `${(n / 1_000).toFixed(1)}K`;
  if (n >= 1_000) return `${(n / 1_000).toFixed(2)}K`;
  return Math.round(n).toString();
}

export function formatWindowValue(w: QuotaWindow): string {
  if (w.unit === "tokens" && w.used_value != null) {
    const used = formatTokens(w.used_value);
    if (w.limit_value != null && w.limit_value > 0) {
      return `${used} / ${formatTokens(w.limit_value)}`;
    }
    return `${used} tok`;
  }
  if (w.used_value != null && w.limit_value != null && w.unit !== "%") {
    return `${w.used_value} / ${w.limit_value} ${w.unit}`;
  }
  if (w.used_percent != null) {
    return `${Math.round(w.used_percent)}%`;
  }
  if (w.used_value != null) {
    return `${w.used_value} ${w.unit}`;
  }
  return "--";
}

export function formatCountdown(
  resetsAt: string | null,
  fallbackSeconds: number | null,
  nowMs: number,
): string | null {
  let diffSec: number | null = null;
  if (resetsAt) {
    const parsed = Date.parse(resetsAt);
    if (!Number.isNaN(parsed)) {
      diffSec = Math.max(0, Math.floor((parsed - nowMs) / 1000));
    }
  } else if (fallbackSeconds != null) {
    diffSec = Math.max(0, fallbackSeconds);
  }
  if (diffSec == null) return null;
  if (diffSec <= 0) return "まもなくリセット";

  const days = Math.floor(diffSec / 86400);
  const hours = Math.floor((diffSec % 86400) / 3600);
  const mins = Math.floor((diffSec % 3600) / 60);

  if (days > 0) return `あと ${days}日 ${hours}時間`;
  if (hours > 0) return `あと ${hours}時間 ${mins}分`;
  return `あと ${Math.max(1, mins)}分`;
}

export function getSeverityColor(percent: number | null, accent: string): string {
  if (percent == null) return "rgba(148, 163, 184, 0.35)";
  if (percent >= 88) return "#F43F5E";
  if (percent >= 70) return "#F59E0B";
  return accent;
}

export function formatTimeShort(iso: string): string {
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return "--:--";
  return d.toLocaleTimeString("ja-JP", {
    hour: "2-digit",
    minute: "2-digit",
    second: "2-digit",
  });
}

import { memo, useState } from "react";
import {
  ChevronDown,
  ChevronUp,
  LogIn,
  LogOut,
  Pin,
  Terminal,
} from "lucide-react";
import type { ProviderSnapshot, QuotaWindow } from "../types";
import {
  formatCountdown,
  formatTokens,
  formatWindowValue,
  getSeverityColor,
} from "../lib/format";

interface ProviderCardProps {
  provider: ProviderSnapshot;
  nowMs: number;
  hasStoredSession: boolean;
  onTogglePin: (providerId: string) => void;
  onWebLogin: (providerId: string, name: string) => void;
  onCliLogin: (providerId: string, name: string) => void;
  onLogout: (providerId: string) => void;
}

const STATUS_LABELS: Record<ProviderSnapshot["status"], string> = {
  connected: "接続中",
  local_only: "ローカル",
  not_configured: "未接続",
  error: "要確認",
};

const WEB_LOGIN_SUPPORTED = new Set([
  "opencode",
  "claude",
  "chatgpt",
  "cursor",
  "devin",
]);

const CLI_LOGIN_SUPPORTED = new Set(["gemini", "opencode"]);

function QuotaBarRow({
  windowData,
  accent,
  nowMs,
}: {
  windowData: QuotaWindow;
  accent: string;
  nowMs: number;
}) {
  const pct = windowData.used_percent;
  const barColor = getSeverityColor(pct, accent);
  const countdown = formatCountdown(
    windowData.resets_at,
    windowData.reset_after_seconds,
    nowMs,
  );

  return (
    <div className="quota-row">
      <div className="quota-meta">
        <span className="quota-label">{windowData.label}</span>
        <div className="quota-values">
          {countdown && <span className="quota-reset">{countdown}</span>}
          <span
            className="quota-pct"
            style={{ color: pct != null && pct >= 70 ? barColor : undefined }}
          >
            {formatWindowValue(windowData)}
            {pct != null && windowData.unit !== "%" ? ` (${Math.round(pct)}%)` : ""}
          </span>
        </div>
      </div>
      <div className="progress-track">
        <div
          className="progress-fill"
          style={{
            width: `${Math.min(100, Math.max(0, pct ?? 0))}%`,
            backgroundColor: barColor,
            boxShadow: pct && pct > 0 ? `0 0 8px ${barColor}55` : undefined,
          }}
        />
      </div>
    </div>
  );
}

export const ProviderCard = memo(function ProviderCard({
  provider,
  nowMs,
  hasStoredSession,
  onTogglePin,
  onWebLogin,
  onCliLogin,
  onLogout,
}: ProviderCardProps) {
  const [expanded, setExpanded] = useState(false);

  const hasWindows =
    provider.five_hour != null ||
    provider.weekly != null ||
    provider.extra_windows.length > 0;

  const supportsWeb = WEB_LOGIN_SUPPORTED.has(provider.id);
  const supportsCli = CLI_LOGIN_SUPPORTED.has(provider.id);
  const needsLoginCta =
    (supportsWeb || supportsCli) &&
    (provider.status === "not_configured" ||
      provider.status === "error" ||
      (provider.status === "local_only" &&
        (provider.id === "opencode" || provider.id === "gemini")));

  return (
    <div
      className={`provider-card ${provider.pinned_in_minibar ? "is-pinned" : ""}`}
    >
      <div className="card-top">
        <button
          type="button"
          className="card-title-btn"
          onClick={() => setExpanded((v) => !v)}
          title="クリックで詳細を開閉"
        >
          <span
            className="provider-badge"
            style={{
              backgroundColor: provider.accent_color,
              boxShadow: `0 0 8px ${provider.accent_color}55`,
            }}
          />
          <span className="provider-name">{provider.name}</span>
          {provider.plan && <span className="plan-pill">{provider.plan}</span>}
        </button>

        <div className="card-right-tools">
          <span className={`status-pill status-${provider.status}`}>
            {STATUS_LABELS[provider.status]}
          </span>
          <button
            type="button"
            className={`pin-btn ${provider.pinned_in_minibar ? "pinned" : ""}`}
            onClick={(e) => {
              e.stopPropagation();
              onTogglePin(provider.id);
            }}
            title={
              provider.pinned_in_minibar
                ? "ミニバー表示中（クリックで解除）"
                : "タスクバー ミニバーにピン留め"
            }
          >
            <Pin size={11} />
            <span>{provider.pinned_in_minibar ? "表示中" : "ピン"}</span>
          </button>
          <button
            type="button"
            className="icon-btn"
            style={{ width: 22, height: 22 }}
            onClick={() => setExpanded((v) => !v)}
            title="詳細を表示"
          >
            {expanded ? <ChevronUp size={13} /> : <ChevronDown size={13} />}
          </button>
        </div>
      </div>

      {hasWindows ? (
        <div className="quota-grid">
          {provider.five_hour && (
            <QuotaBarRow
              windowData={provider.five_hour}
              accent={provider.accent_color}
              nowMs={nowMs}
            />
          )}
          {provider.weekly && (
            <QuotaBarRow
              windowData={provider.weekly}
              accent={provider.accent_color}
              nowMs={nowMs}
            />
          )}
          {provider.extra_windows.map((w, idx) => (
            <QuotaBarRow
              key={`${w.label}-${idx}`}
              windowData={w}
              accent={provider.accent_color}
              nowMs={nowMs}
            />
          ))}
        </div>
      ) : (
        <div className="empty-hint">{provider.source_label}</div>
      )}

      {provider.tokens && (
        <div className="token-strip">
          <span>
            5h消費: <strong>{formatTokens(provider.tokens.window_5h_tokens)}</strong>
          </span>
          <span>
            7d消費: <strong>{formatTokens(provider.tokens.window_7d_tokens)}</strong>
          </span>
          {provider.tokens.estimated_cost_usd_7d != null && (
            <span>
              7d概算: <strong>${provider.tokens.estimated_cost_usd_7d.toFixed(2)}</strong>
            </span>
          )}
        </div>
      )}

      {provider.error_message && (
        <div className="error-box">{provider.error_message}</div>
      )}

      {needsLoginCta && (
        <div className="login-cta-row">
          {provider.id === "gemini" && (
            <button
              type="button"
              className="btn-login"
              onClick={() => onCliLogin(provider.id, provider.name)}
            >
              <LogIn size={12} /> Google ログイン (Antigravity / agy)
            </button>
          )}
          {supportsWeb && (
            <button
              type="button"
              className="btn-login"
              onClick={() => onWebLogin(provider.id, provider.name)}
            >
              <LogIn size={12} />{" "}
              {provider.id === "opencode"
                ? "OpenCode Console にログイン"
                : `${provider.name} にログイン`}
            </button>
          )}
          {provider.id === "opencode" && (
            <button
              type="button"
              className="btn-ghost"
              onClick={() => onCliLogin(provider.id, provider.name)}
              title="opencode auth login を起動"
            >
              <Terminal size={11} /> CLI認証
            </button>
          )}
        </div>
      )}

      {expanded && (
        <div className="card-details">
          <div className="model-row">
            <span>データソース</span>
            <span>{provider.source_label}</span>
          </div>

          {provider.tokens && (
            <div className="model-row">
              <span>7日間 内訳</span>
              <span>
                In {formatTokens(provider.tokens.input_tokens_7d)} / Out{" "}
                {formatTokens(provider.tokens.output_tokens_7d)}
                {provider.tokens.cache_tokens_7d > 0
                  ? ` / Cache ${formatTokens(provider.tokens.cache_tokens_7d)}`
                  : ""}
              </span>
            </div>
          )}

          {provider.models.length > 0 && (
            <div>
              <div className="section-heading" style={{ marginBottom: 4 }}>
                モデル別内訳
              </div>
              {provider.models.slice(0, 6).map((m) => (
                <div key={m.model} className="model-row">
                  <span>{m.model}</span>
                  <span>
                    {m.used_percent != null
                      ? `${Math.round(m.used_percent)}% 使用`
                      : ""}
                    {m.used_percent != null && m.tokens_7d != null ? " · " : ""}
                    {m.tokens_7d != null ? `${formatTokens(m.tokens_7d)} tok` : ""}
                  </span>
                </div>
              ))}
            </div>
          )}

          {provider.detected_path && (
            <div className="path-note">検出元: {provider.detected_path}</div>
          )}

          {(supportsWeb || supportsCli || hasStoredSession) && (
            <div className="login-cta-row" style={{ marginTop: 4 }}>
              {provider.id === "gemini" && (
                <button
                  type="button"
                  className="btn-ghost"
                  onClick={() => onCliLogin(provider.id, provider.name)}
                >
                  <LogIn size={11} /> Google 再ログイン
                </button>
              )}
              {supportsWeb && (
                <button
                  type="button"
                  className="btn-ghost"
                  onClick={() => onWebLogin(provider.id, provider.name)}
                >
                  <LogIn size={11} /> Web 再ログイン
                </button>
              )}
              {hasStoredSession && (
                <button
                  type="button"
                  className="btn-ghost btn-danger"
                  onClick={() => onLogout(provider.id)}
                >
                  <LogOut size={11} /> ログアウト
                </button>
              )}
            </div>
          )}
        </div>
      )}
    </div>
  );
});

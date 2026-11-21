export type ProviderCategory = "core" | "harness" | "coding_agent" | "custom";
export type ProviderStatus = "connected" | "local_only" | "not_configured" | "error";
export type WindowKind = "five_hour" | "weekly" | "daily" | "monthly" | "custom";
export type CustomProviderKind = "http_json" | "local_jsonl" | "manual";

export interface QuotaWindow {
  label: string;
  window_kind: WindowKind;
  used_percent: number | null;
  remaining_percent: number | null;
  used_value: number | null;
  limit_value: number | null;
  unit: string;
  resets_at: string | null;
  reset_after_seconds: number | null;
}

export interface TokenBreakdown {
  window_5h_tokens: number;
  window_7d_tokens: number;
  input_tokens_7d: number;
  output_tokens_7d: number;
  cache_tokens_7d: number;
  estimated_cost_usd_7d: number | null;
}

export interface ModelQuota {
  model: string;
  used_percent: number | null;
  remaining_percent: number | null;
  tokens_7d: number | null;
  resets_at: string | null;
}

export interface ProviderSnapshot {
  id: string;
  name: string;
  short_name: string;
  category: ProviderCategory;
  accent_color: string;
  status: ProviderStatus;
  plan: string | null;
  source_label: string;
  five_hour: QuotaWindow | null;
  weekly: QuotaWindow | null;
  extra_windows: QuotaWindow[];
  tokens: TokenBreakdown | null;
  models: ModelQuota[];
  detected_path: string | null;
  error_message: string | null;
  updated_at: string;
  pinned_in_minibar: boolean;
}

export interface UsageDashboardPayload {
  providers: ProviderSnapshot[];
  fetched_at: string;
  demo_mode: boolean;
}

export interface MiniBarPosition {
  x: number;
  y: number;
}

export interface BuiltinProviderSettings {
  enabled: boolean;
  pinned_in_minibar: boolean;
  api_key?: string | null;
  custom_path?: string | null;
  extra_id?: string | null;
  budget_5h_tokens?: number | null;
  budget_7d_tokens?: number | null;
  budget_5h_units?: number | null;
  budget_7d_units?: number | null;
}

export interface CustomProviderConfig {
  id: string;
  name: string;
  short_name: string;
  category: ProviderCategory;
  accent_color: string;
  enabled: boolean;
  pinned_in_minibar: boolean;
  kind: CustomProviderKind;
  endpoint_url?: string | null;
  http_method?: string | null;
  headers: Record<string, string>;
  five_hour_percent_path?: string | null;
  weekly_percent_path?: string | null;
  five_hour_reset_path?: string | null;
  weekly_reset_path?: string | null;
  log_dir?: string | null;
  budget_5h_tokens?: number | null;
  budget_7d_tokens?: number | null;
  manual_5h_used?: number | null;
  manual_5h_limit?: number | null;
  manual_7d_used?: number | null;
  manual_7d_limit?: number | null;
  manual_unit?: string | null;
}

export interface AppConfig {
  poll_interval_seconds: number;
  show_minibar: boolean;
  auto_hide_popover: boolean;
  demo_mode: boolean;
  minibar_position: MiniBarPosition | null;
  builtins: Record<string, BuiltinProviderSettings>;
  custom_providers: CustomProviderConfig[];
}

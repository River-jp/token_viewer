use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ProviderCategory {
    Core,
    Harness,
    CodingAgent,
    Custom,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ProviderStatus {
    Connected,
    LocalOnly,
    NotConfigured,
    Error,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum WindowKind {
    FiveHour,
    Weekly,
    Daily,
    Monthly,
    Custom,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QuotaWindow {
    pub label: String,
    pub window_kind: WindowKind,
    pub used_percent: Option<f64>,
    pub remaining_percent: Option<f64>,
    pub used_value: Option<f64>,
    pub limit_value: Option<f64>,
    pub unit: String,
    pub resets_at: Option<String>,
    pub reset_after_seconds: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct TokenBreakdown {
    pub window_5h_tokens: u64,
    pub window_7d_tokens: u64,
    pub input_tokens_7d: u64,
    pub output_tokens_7d: u64,
    pub cache_tokens_7d: u64,
    pub estimated_cost_usd_7d: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelQuota {
    pub model: String,
    pub used_percent: Option<f64>,
    pub remaining_percent: Option<f64>,
    pub tokens_7d: Option<u64>,
    pub resets_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderSnapshot {
    pub id: String,
    pub name: String,
    pub short_name: String,
    pub category: ProviderCategory,
    pub accent_color: String,
    pub status: ProviderStatus,
    pub plan: Option<String>,
    pub source_label: String,
    pub five_hour: Option<QuotaWindow>,
    pub weekly: Option<QuotaWindow>,
    pub extra_windows: Vec<QuotaWindow>,
    pub tokens: Option<TokenBreakdown>,
    pub models: Vec<ModelQuota>,
    pub detected_path: Option<String>,
    pub error_message: Option<String>,
    pub updated_at: String,
    pub pinned_in_minibar: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UsageDashboardPayload {
    pub providers: Vec<ProviderSnapshot>,
    pub fetched_at: String,
    pub demo_mode: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MiniBarPosition {
    pub x: i32,
    pub y: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct BuiltinProviderSettings {
    pub enabled: bool,
    pub pinned_in_minibar: bool,
    #[serde(default)]
    pub api_key: Option<String>,
    #[serde(default)]
    pub custom_path: Option<String>,
    #[serde(default)]
    pub extra_id: Option<String>,
    #[serde(default)]
    pub budget_5h_tokens: Option<u64>,
    #[serde(default)]
    pub budget_7d_tokens: Option<u64>,
    #[serde(default)]
    pub budget_5h_units: Option<f64>,
    #[serde(default)]
    pub budget_7d_units: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CustomProviderKind {
    HttpJson,
    LocalJsonl,
    Manual,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CustomProviderConfig {
    pub id: String,
    pub name: String,
    pub short_name: String,
    pub category: ProviderCategory,
    pub accent_color: String,
    pub enabled: bool,
    pub pinned_in_minibar: bool,
    pub kind: CustomProviderKind,
    // HTTP JSON fields
    #[serde(default)]
    pub endpoint_url: Option<String>,
    #[serde(default)]
    pub http_method: Option<String>,
    #[serde(default)]
    pub headers: HashMap<String, String>,
    #[serde(default)]
    pub five_hour_percent_path: Option<String>,
    #[serde(default)]
    pub weekly_percent_path: Option<String>,
    #[serde(default)]
    pub five_hour_reset_path: Option<String>,
    #[serde(default)]
    pub weekly_reset_path: Option<String>,
    // Local JSONL fields
    #[serde(default)]
    pub log_dir: Option<String>,
    #[serde(default)]
    pub budget_5h_tokens: Option<u64>,
    #[serde(default)]
    pub budget_7d_tokens: Option<u64>,
    // Manual fields
    #[serde(default)]
    pub manual_5h_used: Option<f64>,
    #[serde(default)]
    pub manual_5h_limit: Option<f64>,
    #[serde(default)]
    pub manual_7d_used: Option<f64>,
    #[serde(default)]
    pub manual_7d_limit: Option<f64>,
    #[serde(default)]
    pub manual_unit: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    pub poll_interval_seconds: u64,
    pub show_minibar: bool,
    pub auto_hide_popover: bool,
    pub demo_mode: bool,
    pub minibar_position: Option<MiniBarPosition>,
    pub builtins: HashMap<String, BuiltinProviderSettings>,
    pub custom_providers: Vec<CustomProviderConfig>,
}

impl Default for AppConfig {
    fn default() -> Self {
        let mut builtins = HashMap::new();
        builtins.insert(
            "claude".to_string(),
            BuiltinProviderSettings {
                enabled: true,
                pinned_in_minibar: true,
                ..Default::default()
            },
        );
        builtins.insert(
            "chatgpt".to_string(),
            BuiltinProviderSettings {
                enabled: true,
                pinned_in_minibar: true,
                ..Default::default()
            },
        );
        builtins.insert(
            "gemini".to_string(),
            BuiltinProviderSettings {
                enabled: true,
                pinned_in_minibar: true,
                ..Default::default()
            },
        );
        builtins.insert(
            "opencode".to_string(),
            BuiltinProviderSettings {
                enabled: true,
                pinned_in_minibar: false,
                budget_5h_tokens: Some(5_000_000),
                budget_7d_tokens: Some(50_000_000),
                ..Default::default()
            },
        );
        builtins.insert(
            "devin".to_string(),
            BuiltinProviderSettings {
                enabled: true,
                pinned_in_minibar: false,
                budget_5h_units: Some(15.0),
                budget_7d_units: Some(100.0),
                ..Default::default()
            },
        );
        builtins.insert(
            "cursor".to_string(),
            BuiltinProviderSettings {
                enabled: true,
                pinned_in_minibar: false,
                ..Default::default()
            },
        );
        builtins.insert(
            "copilot".to_string(),
            BuiltinProviderSettings {
                enabled: true,
                pinned_in_minibar: false,
                ..Default::default()
            },
        );

        Self {
            poll_interval_seconds: 60,
            show_minibar: true,
            auto_hide_popover: true,
            demo_mode: false,
            minibar_position: None,
            builtins,
            custom_providers: Vec::new(),
        }
    }
}

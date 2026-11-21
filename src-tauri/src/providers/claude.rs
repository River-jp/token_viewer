use crate::auth;
use crate::models::{
    BuiltinProviderSettings, ModelQuota, ProviderCategory, ProviderSnapshot, ProviderStatus,
    QuotaWindow, TokenBreakdown, WindowKind,
};
use crate::providers::{make_percent_window, make_value_window};
use chrono::{DateTime, Duration, Utc};
use reqwest::Client;
use serde::Deserialize;
use serde_json::Value;
use std::collections::HashMap;
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use walkdir::WalkDir;

#[derive(Debug, Deserialize)]
struct ClaudeUsageResponse {
    five_hour: Option<ClaudeWindow>,
    seven_day: Option<ClaudeWindow>,
    seven_day_opus: Option<ClaudeWindow>,
    seven_day_sonnet: Option<ClaudeWindow>,
    extra_usage: Option<ClaudeExtraUsage>,
}

#[derive(Debug, Deserialize)]
struct ClaudeWindow {
    utilization: Option<f64>,
    resets_at: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ClaudeExtraUsage {
    is_enabled: Option<bool>,
    monthly_limit: Option<f64>,
    used_credits: Option<f64>,
    utilization: Option<f64>,
}

struct ClaudeCredentials {
    access_token: String,
    subscription_type: Option<String>,
    detected_path: String,
}

fn find_credentials(settings: &BuiltinProviderSettings) -> Option<ClaudeCredentials> {
    if let Some(key) = settings.api_key.as_ref().filter(|s| !s.trim().is_empty()) {
        return Some(ClaudeCredentials {
            access_token: key.trim().to_string(),
            subscription_type: None,
            detected_path: "設定のOAuthトークン".to_string(),
        });
    }

    if let Ok(env_token) = std::env::var("CLAUDE_CODE_OAUTH_TOKEN") {
        if !env_token.trim().is_empty() {
            return Some(ClaudeCredentials {
                access_token: env_token.trim().to_string(),
                subscription_type: None,
                detected_path: "env:CLAUDE_CODE_OAUTH_TOKEN".to_string(),
            });
        }
    }

    let mut candidates = Vec::new();
    if let Some(custom) = settings.custom_path.as_ref().filter(|s| !s.trim().is_empty()) {
        candidates.push(PathBuf::from(custom));
    }
    if let Some(home) = dirs::home_dir() {
        candidates.push(home.join(".claude").join(".credentials.json"));
        candidates.push(home.join(".claude").join("credentials.json"));
    }

    for path in candidates {
        if !path.exists() {
            continue;
        }
        let Ok(raw) = fs::read_to_string(&path) else {
            continue;
        };
        let Ok(val) = serde_json::from_str::<Value>(&raw) else {
            continue;
        };

        let oauth = val.get("claudeAiOauth").unwrap_or(&val);
        if let Some(token) = oauth
            .get("accessToken")
            .or_else(|| oauth.get("access_token"))
            .and_then(|v| v.as_str())
        {
            if !token.trim().is_empty() {
                let sub = oauth
                    .get("subscriptionType")
                    .or_else(|| oauth.get("rateLimitTier"))
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string());
                return Some(ClaudeCredentials {
                    access_token: token.to_string(),
                    subscription_type: sub,
                    detected_path: path.display().to_string(),
                });
            }
        }
    }

    None
}

async fn fetch_claude_web_cookie(
    client: &Client,
    cookie_header: &str,
) -> Result<(ClaudeUsageResponse, Option<String>), String> {
    let orgs_resp = client
        .get("https://claude.ai/api/organizations")
        .header("Cookie", cookie_header)
        .header("Accept", "application/json")
        .send()
        .await
        .map_err(|e| format!("claude.ai 通信エラー: {e}"))?;

    if !orgs_resp.status().is_success() {
        return Err(format!(
            "claude.ai HTTP {}（再ログインしてください）",
            orgs_resp.status().as_u16()
        ));
    }

    let orgs = orgs_resp
        .json::<Vec<Value>>()
        .await
        .map_err(|e| format!("Organization解析失敗: {e}"))?;
    let org = orgs
        .first()
        .ok_or_else(|| "Claude Organization が見つかりません".to_string())?;
    let org_uuid = org
        .get("uuid")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "Organization UUID が取得できませんでした".to_string())?;
    let plan = org
        .get("rate_limit_tier")
        .or_else(|| org.get("billing_type"))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());

    let usage_url = format!("https://claude.ai/api/organizations/{org_uuid}/usage");
    let usage_resp = client
        .get(&usage_url)
        .header("Cookie", cookie_header)
        .header("Accept", "application/json")
        .send()
        .await
        .map_err(|e| format!("Claude Usage 通信エラー: {e}"))?;

    if !usage_resp.status().is_success() {
        return Err(format!(
            "Claude Web Usage HTTP {}",
            usage_resp.status().as_u16()
        ));
    }
    let parsed = usage_resp
        .json::<ClaudeUsageResponse>()
        .await
        .map_err(|e| format!("Usage解析失敗: {e}"))?;
    Ok((parsed, plan))
}

fn scan_local_claude_tokens() -> (Option<TokenBreakdown>, Vec<ModelQuota>, Option<String>) {
    let Some(home) = dirs::home_dir() else {
        return (None, Vec::new(), None);
    };
    let projects_dir = home.join(".claude").join("projects");
    if !projects_dir.exists() {
        return (None, Vec::new(), None);
    }

    let now = Utc::now();
    let cutoff_5h = now - Duration::hours(5);
    let cutoff_7d = now - Duration::days(7);

    let mut breakdown = TokenBreakdown::default();
    let mut model_tokens: HashMap<String, u64> = HashMap::new();
    let mut found_any = false;

    for entry in WalkDir::new(&projects_dir)
        .max_depth(4)
        .into_iter()
        .flatten()
    {
        if !entry.file_type().is_file() {
            continue;
        }
        if entry.path().extension().and_then(|s| s.to_str()) != Some("jsonl") {
            continue;
        }
        if let Ok(meta) = entry.metadata() {
            if let Ok(modified) = meta.modified() {
                let mod_dt: DateTime<Utc> = modified.into();
                if mod_dt < now - Duration::days(8) {
                    continue;
                }
            }
        }

        let Ok(file) = fs::File::open(entry.path()) else {
            continue;
        };
        let reader = BufReader::new(file);
        for line in reader.lines().map_while(Result::ok) {
            if !line.contains("\"usage\"") {
                continue;
            }
            let Ok(v) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            let ts = v
                .get("timestamp")
                .and_then(|t| t.as_str())
                .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
                .map(|d| d.with_timezone(&Utc));

            let Some(ts) = ts else {
                continue;
            };
            if ts < cutoff_7d {
                continue;
            }

            let msg = v.get("message").unwrap_or(&v);
            let Some(usage) = msg.get("usage") else {
                continue;
            };

            let inp = usage
                .get("input_tokens")
                .and_then(|x| x.as_u64())
                .unwrap_or(0);
            let out = usage
                .get("output_tokens")
                .and_then(|x| x.as_u64())
                .unwrap_or(0);
            let cache_read = usage
                .get("cache_read_input_tokens")
                .and_then(|x| x.as_u64())
                .unwrap_or(0);
            let cache_create = usage
                .get("cache_creation_input_tokens")
                .and_then(|x| x.as_u64())
                .unwrap_or(0);
            let total = inp + out + cache_read + cache_create;
            if total == 0 {
                continue;
            }

            found_any = true;
            breakdown.window_7d_tokens += total;
            breakdown.input_tokens_7d += inp;
            breakdown.output_tokens_7d += out;
            breakdown.cache_tokens_7d += cache_read + cache_create;
            if ts >= cutoff_5h {
                breakdown.window_5h_tokens += total;
            }

            if let Some(model) = msg.get("model").and_then(|m| m.as_str()) {
                *model_tokens.entry(model.to_string()).or_insert(0) += total;
            }
        }
    }

    let mut model_list: Vec<ModelQuota> = model_tokens
        .into_iter()
        .map(|(model, toks)| ModelQuota {
            model,
            used_percent: None,
            remaining_percent: None,
            tokens_7d: Some(toks),
            resets_at: None,
        })
        .collect();
    model_list.sort_by(|a, b| b.tokens_7d.cmp(&a.tokens_7d));

    if found_any {
        (
            Some(breakdown),
            model_list,
            Some(projects_dir.display().to_string()),
        )
    } else {
        (None, Vec::new(), None)
    }
}

fn apply_claude_usage(
    data: ClaudeUsageResponse,
    five_hour: &mut Option<QuotaWindow>,
    weekly: &mut Option<QuotaWindow>,
    extra_windows: &mut Vec<QuotaWindow>,
    models: &mut Vec<ModelQuota>,
) {
    if let Some(w) = data.five_hour {
        if let Some(u) = w.utilization {
            *five_hour = Some(make_percent_window(
                "5時間枠",
                WindowKind::FiveHour,
                u,
                w.resets_at,
                None,
            ));
        }
    }
    if let Some(w) = data.seven_day {
        if let Some(u) = w.utilization {
            *weekly = Some(make_percent_window(
                "1週間枠",
                WindowKind::Weekly,
                u,
                w.resets_at,
                None,
            ));
        }
    }
    if let Some(w) = data.seven_day_opus {
        if let Some(u) = w.utilization {
            models.insert(
                0,
                ModelQuota {
                    model: "Opus (7日枠)".to_string(),
                    used_percent: Some(u),
                    remaining_percent: Some((100.0 - u).max(0.0)),
                    tokens_7d: None,
                    resets_at: w.resets_at,
                },
            );
        }
    }
    if let Some(w) = data.seven_day_sonnet {
        if let Some(u) = w.utilization {
            models.insert(
                0,
                ModelQuota {
                    model: "Sonnet (7日枠)".to_string(),
                    used_percent: Some(u),
                    remaining_percent: Some((100.0 - u).max(0.0)),
                    tokens_7d: None,
                    resets_at: w.resets_at,
                },
            );
        }
    }
    if let Some(extra) = data.extra_usage {
        if extra.is_enabled.unwrap_or(false) {
            if let Some(u) = extra.utilization {
                extra_windows.push(make_percent_window(
                    "Extra Usage",
                    WindowKind::Monthly,
                    u,
                    None,
                    None,
                ));
            } else if let Some(used) = extra.used_credits {
                extra_windows.push(make_value_window(
                    "Extra Credits",
                    WindowKind::Monthly,
                    used,
                    extra.monthly_limit,
                    "credits",
                    None,
                ));
            }
        }
    }
}

pub async fn fetch(client: &Client, settings: &BuiltinProviderSettings) -> ProviderSnapshot {
    let now = Utc::now().to_rfc3339();
    let (local_tokens, mut models, log_path) =
        tokio::task::spawn_blocking(scan_local_claude_tokens)
            .await
            .unwrap_or((None, Vec::new(), None));

    let creds = find_credentials(settings);
    let mut five_hour: Option<QuotaWindow> = None;
    let mut weekly: Option<QuotaWindow> = None;
    let mut extra_windows: Vec<QuotaWindow> = Vec::new();
    let mut plan: Option<String> = creds.as_ref().and_then(|c| c.subscription_type.clone());
    let mut error_message: Option<String> = None;
    let mut status = ProviderStatus::NotConfigured;
    let mut source_label = "未接続（ログインまたはClaude Code認証で取得）".to_string();
    let mut detected_path = creds.as_ref().map(|c| c.detected_path.clone()).or(log_path);

    // 1. Try Claude Code OAuth token
    if let Some(c) = creds {
        let resp = client
            .get("https://api.anthropic.com/api/oauth/usage")
            .header("Authorization", format!("Bearer {}", c.access_token))
            .header("anthropic-beta", "oauth-2025-04-20")
            .header("User-Agent", "claude-code/2.1.0")
            .header("Accept", "application/json")
            .send()
            .await;

        match resp {
            Ok(r) if r.status().is_success() => {
                if let Ok(data) = r.json::<ClaudeUsageResponse>().await {
                    status = ProviderStatus::Connected;
                    source_label = if local_tokens.is_some() {
                        "Claude Code OAuth + ローカルログ".to_string()
                    } else {
                        "Claude Code OAuth API".to_string()
                    };
                    apply_claude_usage(
                        data,
                        &mut five_hour,
                        &mut weekly,
                        &mut extra_windows,
                        &mut models,
                    );
                    if plan.is_none() {
                        plan = Some("Claude Pro / Max".to_string());
                    }
                }
            }
            Ok(r) => {
                error_message = Some(format!("OAuth API HTTP {}", r.status().as_u16()));
            }
            Err(e) => {
                error_message = Some(format!("通信エラー: {e}"));
            }
        }
    }

    // 2. Try logged-in claude.ai WebView session cookie
    if status != ProviderStatus::Connected {
        if let Some(sess) = auth::get_session("claude") {
            if let Some(cookie) = sess.cookie_header {
                match fetch_claude_web_cookie(client, &cookie).await {
                    Ok((data, web_plan)) => {
                        status = ProviderStatus::Connected;
                        source_label = "claude.ai ログインセッション".to_string();
                        detected_path = Some("アプリ内ログイン (claude.ai)".to_string());
                        error_message = None;
                        apply_claude_usage(
                            data,
                            &mut five_hour,
                            &mut weekly,
                            &mut extra_windows,
                            &mut models,
                        );
                        if plan.is_none() {
                            plan = web_plan.or_else(|| Some("Claude Pro / Max".to_string()));
                        }
                    }
                    Err(err) => {
                        error_message = Some(err);
                    }
                }
            }
        }
    }

    // 3. Fallback to local logs
    if status != ProviderStatus::Connected {
        if let Some(ref toks) = local_tokens {
            status = ProviderStatus::LocalOnly;
            source_label = "Claude Code ローカルログのみ".to_string();
            if let Some(b5) = settings.budget_5h_tokens {
                five_hour = Some(make_value_window(
                    "5時間トークン",
                    WindowKind::FiveHour,
                    toks.window_5h_tokens as f64,
                    Some(b5 as f64),
                    "tokens",
                    None,
                ));
            }
            if let Some(b7) = settings.budget_7d_tokens {
                weekly = Some(make_value_window(
                    "1週間トークン",
                    WindowKind::Weekly,
                    toks.window_7d_tokens as f64,
                    Some(b7 as f64),
                    "tokens",
                    None,
                ));
            }
        } else if error_message.is_some() {
            status = ProviderStatus::Error;
        }
    }

    ProviderSnapshot {
        id: "claude".to_string(),
        name: "Claude".to_string(),
        short_name: "CLD".to_string(),
        category: ProviderCategory::Core,
        accent_color: "#D97757".to_string(),
        status,
        plan,
        source_label,
        five_hour,
        weekly,
        extra_windows,
        tokens: local_tokens,
        models,
        detected_path,
        error_message,
        updated_at: now,
        pinned_in_minibar: settings.pinned_in_minibar,
    }
}

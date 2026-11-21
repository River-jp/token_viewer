use crate::auth;
use crate::models::{
    BuiltinProviderSettings, ModelQuota, ProviderCategory, ProviderSnapshot, ProviderStatus,
    QuotaWindow, TokenBreakdown, WindowKind,
};
use crate::providers::{clamp_percent, make_percent_window, make_value_window};
use chrono::{DateTime, Duration, Utc};
use reqwest::Client;
use serde::Deserialize;
use serde_json::{json, Value};
use std::fs;
use std::path::PathBuf;
use walkdir::WalkDir;

struct GeminiCreds {
    access_token: String,
    refresh_token: Option<String>,
    client_id: Option<String>,
    client_secret: Option<String>,
    expiry_date_ms: Option<i64>,
    project_id: Option<String>,
    detected_path: String,
    source_file: Option<PathBuf>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LoadCodeAssistResp {
    cloudaicompanion_project: Option<String>,
    current_tier: Option<TierInfo>,
}

#[derive(Debug, Deserialize)]
struct TierInfo {
    name: Option<String>,
    id: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RetrieveQuotaResp {
    buckets: Option<Vec<GeminiBucket>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GeminiBucket {
    model_id: Option<String>,
    bucket_id: Option<String>,
    remaining_fraction: Option<f64>,
    reset_time: Option<String>,
}

struct AgyUsageResult {
    five_hour: Option<QuotaWindow>,
    weekly: Option<QuotaWindow>,
    extra_windows: Vec<QuotaWindow>,
    models: Vec<ModelQuota>,
    binary_path: String,
}

pub fn find_agy_binary(settings: &BuiltinProviderSettings) -> Option<PathBuf> {
    if let Some(custom) = settings.custom_path.as_ref().filter(|s| !s.trim().is_empty()) {
        let p = PathBuf::from(custom);
        if p.exists()
            && p.file_name()
                .and_then(|n| n.to_str())
                .map(|n| n.to_lowercase().contains("agy"))
                .unwrap_or(false)
        {
            return Some(p);
        }
    }

    let mut candidates = Vec::new();
    if let Some(local) = dirs::data_local_dir() {
        candidates.push(local.join("agy").join("bin").join("agy.exe"));
        candidates.push(local.join("Programs").join("agy").join("agy.exe"));
    }
    if let Some(home) = dirs::home_dir() {
        candidates.push(home.join(".local").join("bin").join("agy.exe"));
        candidates.push(home.join(".local").join("bin").join("agy"));
    }
    if let Ok(path_var) = std::env::var("PATH") {
        for dir in std::env::split_paths(&path_var) {
            candidates.push(dir.join("agy.exe"));
            candidates.push(dir.join("agy.cmd"));
            candidates.push(dir.join("agy"));
        }
    }

    candidates.into_iter().find(|p| p.exists())
}

fn extract_percent_from_text(text: &str) -> Option<f64> {
    let pct_idx = text.find('%')?;
    let prefix = &text[..pct_idx];
    let num_str: String = prefix
        .chars()
        .rev()
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .collect::<String>()
        .chars()
        .rev()
        .collect();
    num_str.parse::<f64>().ok()
}

fn extract_iso_timestamp(text: &str) -> Option<String> {
    for token in text.split(|c: char| c.is_whitespace() || c == '\t' || c == '|') {
        let cleaned = token.trim_matches(|c: char| c == '(' || c == ')' || c == ',' || c == ';');
        if cleaned.len() >= 19
            && cleaned.contains('T')
            && DateTime::parse_from_rfc3339(cleaned).is_ok()
        {
            return Some(cleaned.to_string());
        }
    }
    None
}

fn parse_agy_usage_text(
    text: &str,
) -> (
    Option<QuotaWindow>,
    Option<QuotaWindow>,
    Vec<QuotaWindow>,
    Vec<ModelQuota>,
) {
    let mut five_hour: Option<QuotaWindow> = None;
    let mut weekly: Option<QuotaWindow> = None;
    let mut extra_windows: Vec<QuotaWindow> = Vec::new();
    let mut models: Vec<ModelQuota> = Vec::new();

    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() || !line.contains('%') {
            continue;
        }

        let parts: Vec<&str> = if line.contains('\t') {
            line.split('\t').map(str::trim).filter(|s| !s.is_empty()).collect()
        } else if line.contains('|') {
            line.split('|').map(str::trim).filter(|s| !s.is_empty()).collect()
        } else {
            vec![line]
        };

        let Some(raw_pct) = extract_percent_from_text(line) else {
            continue;
        };
        let lower = line.to_lowercase();
        let is_remaining = lower.contains("remaining")
            || lower.contains("left")
            || lower.contains("残");
        let is_used = lower.contains("used") || lower.contains("使用");
        let used_pct = if is_remaining || !is_used {
            clamp_percent((100.0 - raw_pct).clamp(0.0, 100.0))
        } else {
            clamp_percent(raw_pct.clamp(0.0, 100.0))
        };
        let rem_pct = clamp_percent((100.0 - used_pct).max(0.0));
        let resets_at = extract_iso_timestamp(line);

        let is_five_hour = lower.contains("five hour")
            || lower.contains("5 hour")
            || lower.contains("5-hour")
            || lower.contains("5h")
            || lower.contains("5時間");
        let is_weekly = lower.contains("weekly")
            || lower.contains("7 day")
            || lower.contains("7-day")
            || lower.contains("7d")
            || lower.contains("週間");

        let pool_name = parts.first().copied().unwrap_or("Gemini");
        let pool_lower = pool_name.to_lowercase();
        let is_gemini_pool = pool_lower.contains("gemini")
            || (!pool_lower.contains("claude") && !pool_lower.contains("gpt"));

        if is_gemini_pool {
            if is_five_hour && five_hour.is_none() {
                five_hour = Some(make_percent_window(
                    "5時間枠",
                    WindowKind::FiveHour,
                    used_pct,
                    resets_at.clone(),
                    None,
                ));
            } else if is_weekly && weekly.is_none() {
                weekly = Some(make_percent_window(
                    "1週間枠",
                    WindowKind::Weekly,
                    used_pct,
                    resets_at.clone(),
                    None,
                ));
            }
            let model_label = if is_five_hour {
                format!("{pool_name} (5時間枠)")
            } else if is_weekly {
                format!("{pool_name} (1週間枠)")
            } else {
                pool_name.to_string()
            };
            models.push(ModelQuota {
                model: model_label,
                used_percent: Some(used_pct),
                remaining_percent: Some(rem_pct),
                tokens_7d: None,
                resets_at,
            });
        } else {
            let suffix = if is_five_hour {
                "5時間枠"
            } else if is_weekly {
                "1週間枠"
            } else {
                "枠"
            };
            let kind = if is_five_hour {
                WindowKind::FiveHour
            } else if is_weekly {
                WindowKind::Weekly
            } else {
                WindowKind::Custom
            };
            extra_windows.push(make_percent_window(
                &format!("AGY {pool_name} ({suffix})"),
                kind,
                used_pct,
                resets_at.clone(),
                None,
            ));
            models.push(ModelQuota {
                model: format!("{pool_name} ({suffix})"),
                used_percent: Some(used_pct),
                remaining_percent: Some(rem_pct),
                tokens_7d: None,
                resets_at,
            });
        }
    }

    (five_hour, weekly, extra_windows, models)
}

async fn fetch_via_agy(settings: &BuiltinProviderSettings) -> Result<AgyUsageResult, String> {
    let Some(agy_bin) = find_agy_binary(settings) else {
        return Err("NO_AGY".to_string());
    };
    let bin_display = agy_bin.display().to_string();

    let mut cmd = tokio::process::Command::new(&agy_bin);
    cmd.args(["-p", "/usage", "--output-format", "json", "--print-timeout", "15s"]);

    #[cfg(target_os = "windows")]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let output = tokio::time::timeout(std::time::Duration::from_secs(18), cmd.output())
        .await
        .map_err(|_| "agy /usage がタイムアウトしました".to_string())?
        .map_err(|e| format!("agy 実行エラー: {e}"))?;

    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();

    if !output.status.success() && stdout.is_empty() {
        return Err(if stderr.is_empty() {
            "Antigravity (agy) が未ログインです。「Google ログイン (Antigravity)」からサインインしてください。".to_string()
        } else {
            format!("agy エラー: {stderr}")
        });
    }

    let response_text = if let Ok(v) = serde_json::from_str::<Value>(&stdout) {
        if let Some(err) = v.get("error").and_then(|e| e.as_str()).filter(|s| !s.is_empty()) {
            return Err(format!("Antigravity: {err}"));
        }
        v.get("response")
            .and_then(|r| r.as_str())
            .unwrap_or(&stdout)
            .to_string()
    } else {
        stdout
    };

    let (five_hour, weekly, extra_windows, models) = parse_agy_usage_text(&response_text);
    if five_hour.is_none() && weekly.is_none() && extra_windows.is_empty() {
        return Err(if response_text.to_lowercase().contains("login")
            || response_text.to_lowercase().contains("auth")
        {
            "Antigravity (agy) のログインが必要です。「Google ログイン (Antigravity)」を実行してください。".to_string()
        } else {
            "agy /usage からクォータ情報を取得できませんでした（ログイン状態を確認してください）".to_string()
        });
    }

    Ok(AgyUsageResult {
        five_hour,
        weekly,
        extra_windows,
        models,
        binary_path: bin_display,
    })
}

fn find_gemini_creds(settings: &BuiltinProviderSettings) -> Option<GeminiCreds> {
    let env_project = std::env::var("GOOGLE_CLOUD_PROJECT")
        .or_else(|_| std::env::var("GOOGLE_CLOUD_PROJECT_ID"))
        .ok()
        .filter(|s| !s.trim().is_empty());

    if let Some(key) = settings.api_key.as_ref().filter(|s| !s.trim().is_empty()) {
        return Some(GeminiCreds {
            access_token: key.trim().to_string(),
            refresh_token: None,
            client_id: None,
            client_secret: None,
            expiry_date_ms: None,
            project_id: settings.extra_id.clone().or(env_project),
            detected_path: "設定のOAuthトークン".to_string(),
            source_file: None,
        });
    }

    if let Some(sess) = auth::get_session("gemini") {
        if let Some(tok) = sess.access_token.filter(|s| !s.trim().is_empty()) {
            return Some(GeminiCreds {
                access_token: tok,
                refresh_token: sess.refresh_token,
                client_id: None,
                client_secret: None,
                expiry_date_ms: None,
                project_id: sess
                    .extra_id
                    .or_else(|| settings.extra_id.clone())
                    .or(env_project),
                detected_path: "アプリ内保存OAuthセッション".to_string(),
                source_file: None,
            });
        }
    }

    let mut candidates = Vec::new();
    if let Some(custom) = settings.custom_path.as_ref().filter(|s| !s.trim().is_empty()) {
        candidates.push(PathBuf::from(custom));
    }
    if let Some(home) = dirs::home_dir() {
        candidates.push(home.join(".gemini").join("oauth_creds.json"));
    }

    for path in candidates {
        if !path.exists() {
            continue;
        }
        let Ok(raw) = fs::read_to_string(&path) else {
            continue;
        };
        let Ok(v) = serde_json::from_str::<Value>(&raw) else {
            continue;
        };
        if let Some(token) = v
            .get("access_token")
            .or_else(|| v.get("accessToken"))
            .and_then(|x| x.as_str())
        {
            if !token.trim().is_empty() {
                return Some(GeminiCreds {
                    access_token: token.to_string(),
                    refresh_token: v
                        .get("refresh_token")
                        .and_then(|x| x.as_str())
                        .map(|s| s.to_string()),
                    client_id: v
                        .get("client_id")
                        .and_then(|x| x.as_str())
                        .map(|s| s.to_string()),
                    client_secret: v
                        .get("client_secret")
                        .and_then(|x| x.as_str())
                        .map(|s| s.to_string()),
                    expiry_date_ms: v.get("expiry_date").and_then(|x| x.as_i64()),
                    project_id: settings.extra_id.clone().or(env_project),
                    detected_path: path.display().to_string(),
                    source_file: Some(path),
                });
            }
        }
    }

    None
}

async fn try_refresh_google_token(client: &Client, creds: &GeminiCreds) -> Option<String> {
    let refresh_token = creds.refresh_token.as_ref()?;
    let client_id = creds
        .client_id
        .clone()
        .or_else(|| std::env::var("GEMINI_OAUTH_CLIENT_ID").ok())?;
    let mut form = vec![
        ("grant_type", "refresh_token".to_string()),
        ("refresh_token", refresh_token.clone()),
        ("client_id", client_id),
    ];
    if let Some(secret) = creds
        .client_secret
        .clone()
        .or_else(|| std::env::var("GEMINI_OAUTH_CLIENT_SECRET").ok())
    {
        form.push(("client_secret", secret));
    }

    let resp = client
        .post("https://oauth2.googleapis.com/token")
        .form(&form)
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let v = resp.json::<Value>().await.ok()?;
    let new_token = v.get("access_token").and_then(|x| x.as_str())?.to_string();

    if let Some(ref path) = creds.source_file {
        if let Ok(raw) = fs::read_to_string(path) {
            if let Ok(mut doc) = serde_json::from_str::<Value>(&raw) {
                if let Some(obj) = doc.as_object_mut() {
                    obj.insert("access_token".to_string(), json!(new_token));
                    if let Some(exp_sec) = v.get("expires_in").and_then(|x| x.as_i64()) {
                        let exp_ms = (Utc::now() + Duration::seconds(exp_sec)).timestamp_millis();
                        obj.insert("expiry_date".to_string(), json!(exp_ms));
                    }
                    if let Ok(serialized) = serde_json::to_string_pretty(&doc) {
                        let _ = fs::write(path, serialized);
                    }
                }
            }
        }
    }

    Some(new_token)
}

fn scan_gemini_local_tokens() -> Option<TokenBreakdown> {
    let home = dirs::home_dir()?;
    let tmp_dir = home.join(".gemini").join("tmp");
    if !tmp_dir.exists() {
        return None;
    }

    let now = Utc::now();
    let cutoff_5h = now - Duration::hours(5);
    let cutoff_7d = now - Duration::days(7);

    let mut breakdown = TokenBreakdown::default();
    let mut found = false;

    for entry in WalkDir::new(&tmp_dir).max_depth(5).into_iter().flatten() {
        if !entry.file_type().is_file() {
            continue;
        }
        if entry.path().extension().and_then(|s| s.to_str()) != Some("json") {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        let Ok(modified) = meta.modified() else {
            continue;
        };
        let mod_dt: DateTime<Utc> = modified.into();
        if mod_dt < cutoff_7d {
            continue;
        }

        let Ok(raw) = fs::read_to_string(entry.path()) else {
            continue;
        };
        if !raw.contains("tokens") {
            continue;
        }
        let Ok(v) = serde_json::from_str::<Value>(&raw) else {
            continue;
        };
        if let Some(messages) = v.get("messages").and_then(|m| m.as_array()) {
            for msg in messages {
                let ts = msg
                    .get("timestamp")
                    .and_then(|t| t.as_str())
                    .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
                    .map(|d| d.with_timezone(&Utc))
                    .unwrap_or(mod_dt);
                if ts < cutoff_7d {
                    continue;
                }
                if let Some(tok) = msg.get("tokens") {
                    let inp = tok.get("input").and_then(|x| x.as_u64()).unwrap_or(0);
                    let out = tok.get("output").and_then(|x| x.as_u64()).unwrap_or(0);
                    let cached = tok.get("cached").and_then(|x| x.as_u64()).unwrap_or(0);
                    let thoughts = tok.get("thoughts").and_then(|x| x.as_u64()).unwrap_or(0);
                    let total = tok
                        .get("total")
                        .and_then(|x| x.as_u64())
                        .unwrap_or(inp + out + cached + thoughts);
                    if total > 0 {
                        found = true;
                        breakdown.window_7d_tokens += total;
                        breakdown.input_tokens_7d += inp;
                        breakdown.output_tokens_7d += out + thoughts;
                        breakdown.cache_tokens_7d += cached;
                        if ts >= cutoff_5h {
                            breakdown.window_5h_tokens += total;
                        }
                    }
                }
            }
        }
    }

    if found {
        Some(breakdown)
    } else {
        None
    }
}

async fn query_cloudcode_quota(
    client: &Client,
    access_token: &str,
    initial_project_id: Option<String>,
) -> Result<(Option<String>, Option<String>, Vec<GeminiBucket>), u16> {
    let mut project_id = initial_project_id;
    let mut plan: Option<String> = None;

    let load_resp = client
        .post("https://cloudcode-pa.googleapis.com/v1internal:loadCodeAssist")
        .header("Authorization", format!("Bearer {access_token}"))
        .header("Content-Type", "application/json")
        .json(&json!({
            "metadata": {
                "ideType": "GEMINI_CLI",
                "platform": "PLATFORM_UNSPECIFIED",
                "pluginType": "GEMINI"
            }
        }))
        .send()
        .await;

    if let Ok(r) = load_resp {
        if r.status().as_u16() == 401 {
            return Err(401);
        }
        if r.status().is_success() {
            if let Ok(parsed) = r.json::<LoadCodeAssistResp>().await {
                if project_id.is_none() {
                    project_id = parsed.cloudaicompanion_project;
                }
                if let Some(t) = parsed.current_tier {
                    plan = t.name.or(t.id);
                }
            }
        }
    }

    let body = match &project_id {
        Some(pid) => json!({ "project": pid }),
        None => json!({}),
    };

    let quota_resp = client
        .post("https://cloudcode-pa.googleapis.com/v1internal:retrieveUserQuota")
        .header("Authorization", format!("Bearer {access_token}"))
        .header("Content-Type", "application/json")
        .json(&body)
        .send()
        .await
        .map_err(|_| 0u16)?;

    if !quota_resp.status().is_success() {
        return Err(quota_resp.status().as_u16());
    }

    let q = quota_resp
        .json::<RetrieveQuotaResp>()
        .await
        .map_err(|_| 500u16)?;
    Ok((plan, project_id, q.buckets.unwrap_or_default()))
}

pub async fn fetch(client: &Client, settings: &BuiltinProviderSettings) -> ProviderSnapshot {
    let now = Utc::now().to_rfc3339();
    let local_tokens = tokio::task::spawn_blocking(scan_gemini_local_tokens)
        .await
        .ok()
        .flatten();

    // 1. Primary path for individual Google AI Pro / Ultra accounts: Antigravity CLI (`agy -p "/usage" --output-format json`)
    let mut agy_error: Option<String> = None;
    match fetch_via_agy(settings).await {
        Ok(agy) => {
            return ProviderSnapshot {
                id: "gemini".to_string(),
                name: "Gemini".to_string(),
                short_name: "GEM".to_string(),
                category: ProviderCategory::Core,
                accent_color: "#4E8CFF".to_string(),
                status: ProviderStatus::Connected,
                plan: Some("Google AI / Antigravity".to_string()),
                source_label: "Antigravity CLI (agy /usage)".to_string(),
                five_hour: agy.five_hour,
                weekly: agy.weekly,
                extra_windows: agy.extra_windows,
                tokens: local_tokens,
                models: agy.models,
                detected_path: Some(agy.binary_path),
                error_message: None,
                updated_at: now,
                pinned_in_minibar: settings.pinned_in_minibar,
            };
        }
        Err(e) if e != "NO_AGY" => {
            agy_error = Some(e);
        }
        Err(_) => {}
    }

    // 2. Fallback: Gemini CLI OAuth credentials (Workspace / Code Assist)
    let creds = find_gemini_creds(settings);
    let mut five_hour: Option<QuotaWindow> = None;
    let mut weekly: Option<QuotaWindow> = None;
    let mut models: Vec<ModelQuota> = Vec::new();
    let mut plan: Option<String> = None;
    let mut error_message: Option<String> = agy_error;
    let mut status = ProviderStatus::NotConfigured;
    let mut source_label = "未接続（Antigravity / Googleログインで接続）".to_string();
    let detected_path = creds.as_ref().map(|c| c.detected_path.clone());

    if let Some(c) = creds {
        let mut token = c.access_token.clone();

        if let Some(exp_ms) = c.expiry_date_ms {
            if exp_ms <= Utc::now().timestamp_millis() + 30_000 {
                if let Some(refreshed) = try_refresh_google_token(client, &c).await {
                    token = refreshed;
                }
            }
        }

        let mut query_res = query_cloudcode_quota(client, &token, c.project_id.clone()).await;

        if matches!(query_res, Err(401)) {
            if let Some(refreshed) = try_refresh_google_token(client, &c).await {
                query_res = query_cloudcode_quota(client, &refreshed, c.project_id.clone()).await;
            }
        }

        match query_res {
            Ok((detected_plan, _pid, buckets)) => {
                status = ProviderStatus::Connected;
                source_label = "Gemini CLI OAuth Quota".to_string();
                plan = detected_plan.or_else(|| Some("Gemini Code Assist".to_string()));
                error_message = None;

                let mut primary_used: Option<(f64, Option<String>)> = None;
                let mut secondary_used: Option<(f64, Option<String>)> = None;

                for b in buckets {
                    let name = b
                        .model_id
                        .or(b.bucket_id)
                        .unwrap_or_else(|| "gemini".to_string());
                    let rem_frac = b.remaining_fraction.unwrap_or(1.0).clamp(0.0, 1.0);
                    let used_pct = clamp_percent((1.0 - rem_frac) * 100.0);
                    let rem_pct = clamp_percent(rem_frac * 100.0);

                    let is_pro = name.to_lowercase().contains("pro");
                    if is_pro {
                        let replace = primary_used
                            .as_ref()
                            .map(|(u, _)| used_pct >= *u)
                            .unwrap_or(true);
                        if replace {
                            primary_used = Some((used_pct, b.reset_time.clone()));
                        }
                    } else {
                        let replace = secondary_used
                            .as_ref()
                            .map(|(u, _)| used_pct >= *u)
                            .unwrap_or(true);
                        if replace {
                            secondary_used = Some((used_pct, b.reset_time.clone()));
                        }
                    }

                    models.push(ModelQuota {
                        model: name,
                        used_percent: Some(used_pct),
                        remaining_percent: Some(rem_pct),
                        tokens_7d: None,
                        resets_at: b.reset_time,
                    });
                }

                if let Some((u, reset)) = primary_used.or(secondary_used) {
                    five_hour = Some(make_percent_window(
                        "5時間/モデル枠",
                        WindowKind::FiveHour,
                        u,
                        reset,
                        None,
                    ));
                }

                if let Some(ref toks) = local_tokens {
                    let lim = settings.budget_7d_tokens.map(|v| v as f64);
                    weekly = Some(make_value_window(
                        "1週間トークン",
                        WindowKind::Weekly,
                        toks.window_7d_tokens as f64,
                        lim,
                        "tokens",
                        None,
                    ));
                }
            }
            Err(code) => {
                if error_message.is_none() {
                    error_message = Some(format!("Gemini Quota API HTTP {code}"));
                }
                status = if local_tokens.is_some() {
                    ProviderStatus::LocalOnly
                } else {
                    ProviderStatus::Error
                };
            }
        }
    } else if let Some(ref toks) = local_tokens {
        status = ProviderStatus::LocalOnly;
        source_label = "Gemini ローカルログ集計".to_string();
        five_hour = Some(make_value_window(
            "5時間トークン",
            WindowKind::FiveHour,
            toks.window_5h_tokens as f64,
            settings.budget_5h_tokens.map(|v| v as f64),
            "tokens",
            None,
        ));
        weekly = Some(make_value_window(
            "1週間トークン",
            WindowKind::Weekly,
            toks.window_7d_tokens as f64,
            settings.budget_7d_tokens.map(|v| v as f64),
            "tokens",
            None,
        ));
    } else if error_message.is_some() {
        status = ProviderStatus::Error;
    }

    ProviderSnapshot {
        id: "gemini".to_string(),
        name: "Gemini".to_string(),
        short_name: "GEM".to_string(),
        category: ProviderCategory::Core,
        accent_color: "#4E8CFF".to_string(),
        status,
        plan,
        source_label,
        five_hour,
        weekly,
        extra_windows: Vec::new(),
        tokens: local_tokens,
        models,
        detected_path,
        error_message,
        updated_at: now,
        pinned_in_minibar: settings.pinned_in_minibar,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_agy_usage_text_tsv() {
        let sample = "Gemini Models\tWeekly Limit Remaining\t96%\t2026-11-14T02:40:30Z\n\
Gemini Models\tFive Hour Limit Remaining\t95%\t2026-11-07T15:00:09Z\n\
Claude and GPT models\tWeekly Limit Remaining\t80%\t2026-11-14T11:01:57Z\n\
Claude and GPT models\tFive Hour Limit Remaining\t70%\t2026-11-07T16:01:57Z\n";

        let (w5, w7, extra, models) = parse_agy_usage_text(sample);
        let w5 = w5.expect("five_hour should parse");
        let w7 = w7.expect("weekly should parse");
        assert_eq!(w5.used_percent, Some(5.0));
        assert_eq!(w5.remaining_percent, Some(95.0));
        assert_eq!(w5.resets_at.as_deref(), Some("2026-11-07T15:00:09Z"));
        assert_eq!(w7.used_percent, Some(4.0));
        assert_eq!(w7.remaining_percent, Some(96.0));
        assert_eq!(w7.resets_at.as_deref(), Some("2026-11-14T02:40:30Z"));
        assert_eq!(extra.len(), 2);
        assert_eq!(models.len(), 4);
    }
}

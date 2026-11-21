use crate::auth;
use crate::models::{
    BuiltinProviderSettings, ModelQuota, ProviderCategory, ProviderSnapshot, ProviderStatus,
    QuotaWindow, TokenBreakdown, WindowKind,
};
use crate::providers::{make_percent_window, make_value_window};
use chrono::{DateTime, Duration, TimeZone, Utc};
use reqwest::Client;
use rusqlite::{Connection, OpenFlags};
use serde_json::Value;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

fn find_opencode_db(settings: &BuiltinProviderSettings) -> Option<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(custom) = settings.custom_path.as_ref().filter(|s| !s.trim().is_empty()) {
        candidates.push(PathBuf::from(custom));
    }
    if let Some(home) = dirs::home_dir() {
        candidates.push(
            home.join(".local")
                .join("share")
                .join("opencode")
                .join("opencode.db"),
        );
    }
    if let Some(data_dir) = dirs::data_dir() {
        candidates.push(data_dir.join("opencode").join("opencode.db"));
    }
    if let Some(local_dir) = dirs::data_local_dir() {
        candidates.push(local_dir.join("opencode").join("opencode.db"));
    }

    candidates.into_iter().find(|p| p.exists())
}

fn find_opencode_auth_key(settings: &BuiltinProviderSettings) -> Option<(String, String)> {
    if let Some(key) = settings.api_key.as_ref().filter(|s| !s.trim().is_empty()) {
        return Some((key.trim().to_string(), "設定のOpenCodeキー".to_string()));
    }
    for env_name in ["OPENCODE_API_KEY", "OPENCODE_ZEN_API_KEY"] {
        if let Ok(v) = std::env::var(env_name) {
            if !v.trim().is_empty() {
                return Some((v.trim().to_string(), format!("env:{env_name}")));
            }
        }
    }

    let mut candidates = Vec::new();
    if let Some(home) = dirs::home_dir() {
        candidates.push(
            home.join(".local")
                .join("share")
                .join("opencode")
                .join("auth.json"),
        );
    }
    if let Some(data_dir) = dirs::data_dir() {
        candidates.push(data_dir.join("opencode").join("auth.json"));
    }
    if let Some(local_dir) = dirs::data_local_dir() {
        candidates.push(local_dir.join("opencode").join("auth.json"));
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
        for provider_key in ["opencode", "zen", "opencode-go", "go", "black"] {
            if let Some(entry) = v.get(provider_key) {
                if let Some(tok) = entry
                    .get("key")
                    .or_else(|| entry.get("access"))
                    .or_else(|| entry.get("apiKey"))
                    .or_else(|| entry.get("token"))
                    .and_then(|x| x.as_str())
                {
                    if !tok.trim().is_empty() {
                        return Some((tok.to_string(), path.display().to_string()));
                    }
                }
            }
        }
    }
    None
}

fn find_opencode_legacy_storage() -> Option<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(home) = dirs::home_dir() {
        candidates.push(
            home.join(".local")
                .join("share")
                .join("opencode")
                .join("storage")
                .join("message"),
        );
    }
    if let Some(data_dir) = dirs::data_dir() {
        candidates.push(data_dir.join("opencode").join("storage").join("message"));
    }
    if let Some(local_dir) = dirs::data_local_dir() {
        candidates.push(local_dir.join("opencode").join("storage").join("message"));
    }
    candidates.into_iter().find(|p| p.exists())
}

fn parse_epoch_ms_or_sec(raw: i64) -> Option<DateTime<Utc>> {
    if raw > 1_000_000_000_000 {
        Utc.timestamp_millis_opt(raw).single()
    } else if raw > 1_000_000_000 {
        Utc.timestamp_opt(raw, 0).single()
    } else {
        None
    }
}

fn extract_message_tokens(
    data: &Value,
    ts: DateTime<Utc>,
    cutoff_5h: DateTime<Utc>,
    cutoff_7d: DateTime<Utc>,
    breakdown: &mut TokenBreakdown,
    cost_sum: &mut f64,
    model_tokens: &mut HashMap<String, u64>,
) -> bool {
    if ts < cutoff_7d {
        return false;
    }

    let Some(tokens) = data.get("tokens") else {
        return false;
    };

    let inp = tokens.get("input").and_then(|x| x.as_u64()).unwrap_or(0);
    let out = tokens.get("output").and_then(|x| x.as_u64()).unwrap_or(0);
    let reasoning = tokens.get("reasoning").and_then(|x| x.as_u64()).unwrap_or(0);
    let cache = tokens.get("cache");
    let cache_read = cache
        .and_then(|c| c.get("read"))
        .and_then(|x| x.as_u64())
        .unwrap_or(0);
    let cache_write = cache
        .and_then(|c| c.get("write"))
        .and_then(|x| x.as_u64())
        .unwrap_or(0);

    let total = inp + out + reasoning + cache_read + cache_write;
    if total == 0 {
        return false;
    }

    breakdown.window_7d_tokens += total;
    breakdown.input_tokens_7d += inp;
    breakdown.output_tokens_7d += out + reasoning;
    breakdown.cache_tokens_7d += cache_read + cache_write;
    if ts >= cutoff_5h {
        breakdown.window_5h_tokens += total;
    }

    if let Some(cost) = data.get("cost").and_then(|c| c.as_f64()) {
        if cost.is_finite() && cost > 0.0 {
            *cost_sum += cost;
        }
    }

    let provider = data
        .get("providerID")
        .and_then(|x| x.as_str())
        .unwrap_or("");
    let model = data.get("modelID").and_then(|x| x.as_str()).unwrap_or("");
    if !model.is_empty() {
        let label = if !provider.is_empty() {
            format!("{provider}/{model}")
        } else {
            model.to_string()
        };
        *model_tokens.entry(label).or_insert(0) += total;
    }

    true
}

fn read_opencode_sqlite(db_path: &Path) -> Result<(TokenBreakdown, Vec<ModelQuota>), String> {
    let conn = Connection::open_with_flags(
        db_path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|e| format!("SQLite open failed: {e}"))?;
    let _ = conn.busy_timeout(std::time::Duration::from_millis(500));

    let now = Utc::now();
    let cutoff_5h = now - Duration::hours(5);
    let cutoff_7d = now - Duration::days(7);
    let cutoff_7d_ms = cutoff_7d.timestamp_millis();

    let mut breakdown = TokenBreakdown::default();
    let mut cost_sum = 0.0f64;
    let mut model_tokens: HashMap<String, u64> = HashMap::new();
    let mut found_any = false;

    let queries = [
        "SELECT time_created, data FROM message WHERE time_created >= ?1",
        "SELECT time_created, data FROM session_message WHERE time_created >= ?1",
    ];

    for sql in queries {
        if let Ok(mut stmt) = conn.prepare(sql) {
            let rows = stmt.query_map([cutoff_7d_ms], |row| {
                let ts_raw: i64 = row.get(0).unwrap_or(0);
                let data_str: String = row.get(1).unwrap_or_default();
                Ok((ts_raw, data_str))
            });
            if let Ok(iter) = rows {
                for row in iter.flatten() {
                    let Some(ts) = parse_epoch_ms_or_sec(row.0) else {
                        continue;
                    };
                    let Ok(data) = serde_json::from_str::<Value>(&row.1) else {
                        continue;
                    };
                    if extract_message_tokens(
                        &data,
                        ts,
                        cutoff_5h,
                        cutoff_7d,
                        &mut breakdown,
                        &mut cost_sum,
                        &mut model_tokens,
                    ) {
                        found_any = true;
                    }
                }
            }
            if found_any {
                break;
            }
        }
    }

    if cost_sum > 0.0 {
        breakdown.estimated_cost_usd_7d = Some((cost_sum * 100.0).round() / 100.0);
    }

    let mut models: Vec<ModelQuota> = model_tokens
        .into_iter()
        .map(|(model, toks)| ModelQuota {
            model,
            used_percent: None,
            remaining_percent: None,
            tokens_7d: Some(toks),
            resets_at: None,
        })
        .collect();
    models.sort_by(|a, b| b.tokens_7d.cmp(&a.tokens_7d));

    Ok((breakdown, models))
}

fn read_opencode_legacy_dir(dir: &Path) -> (TokenBreakdown, Vec<ModelQuota>) {
    let now = Utc::now();
    let cutoff_5h = now - Duration::hours(5);
    let cutoff_7d = now - Duration::days(7);

    let mut breakdown = TokenBreakdown::default();
    let mut cost_sum = 0.0f64;
    let mut model_tokens: HashMap<String, u64> = HashMap::new();

    for entry in WalkDir::new(dir).max_depth(3).into_iter().flatten() {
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
        let Ok(v) = serde_json::from_str::<Value>(&raw) else {
            continue;
        };
        let ts = v
            .get("time")
            .and_then(|t| t.get("created"))
            .and_then(|x| x.as_i64())
            .and_then(parse_epoch_ms_or_sec)
            .unwrap_or(mod_dt);

        extract_message_tokens(
            &v,
            ts,
            cutoff_5h,
            cutoff_7d,
            &mut breakdown,
            &mut cost_sum,
            &mut model_tokens,
        );
    }

    if cost_sum > 0.0 {
        breakdown.estimated_cost_usd_7d = Some((cost_sum * 100.0).round() / 100.0);
    }

    let mut models: Vec<ModelQuota> = model_tokens
        .into_iter()
        .map(|(model, toks)| ModelQuota {
            model,
            used_percent: None,
            remaining_percent: None,
            tokens_7d: Some(toks),
            resets_at: None,
        })
        .collect();
    models.sort_by(|a, b| b.tokens_7d.cmp(&a.tokens_7d));

    (breakdown, models)
}

fn parse_opencode_go_window(
    obj: &Value,
    label: &str,
    kind: WindowKind,
) -> Option<QuotaWindow> {
    let reset_sec = obj
        .get("resetInSec")
        .or_else(|| obj.get("reset_in_sec"))
        .and_then(|x| x.as_i64());
    let reset_at = obj
        .get("resetsAt")
        .or_else(|| obj.get("resetAt"))
        .and_then(|x| x.as_str())
        .map(|s| s.to_string())
        .or_else(|| reset_sec.map(|s| (Utc::now() + Duration::seconds(s.max(0))).to_rfc3339()));

    if let Some(pct) = obj
        .get("usagePercent")
        .or_else(|| obj.get("usedPercent"))
        .or_else(|| obj.get("percent"))
        .and_then(|x| x.as_f64())
    {
        let mut qw = make_percent_window(label, kind, pct, reset_at, reset_sec);
        if let (Some(u), Some(l)) = (
            obj.get("usageDollars").and_then(|x| x.as_f64()),
            obj.get("limitDollars").and_then(|x| x.as_f64()),
        ) {
            qw.used_value = Some((u * 100.0).round() / 100.0);
            qw.limit_value = Some((l * 100.0).round() / 100.0);
            qw.unit = "USD".to_string();
        }
        return Some(qw);
    }
    if let (Some(u), Some(l)) = (
        obj.get("usageDollars").and_then(|x| x.as_f64()),
        obj.get("limitDollars").and_then(|x| x.as_f64()),
    ) {
        return Some(make_value_window(
            label,
            kind,
            (u * 100.0).round() / 100.0,
            Some((l * 100.0).round() / 100.0),
            "USD",
            reset_at,
        ));
    }
    None
}

async fn fetch_opencode_console_with_cookie(
    client: &Client,
    cookie: &str,
) -> Result<(Option<QuotaWindow>, Option<QuotaWindow>, Vec<QuotaWindow>, Option<String>), String> {
    let orgs_resp = client
        .get("https://opencode.ai/console/api/orgs")
        .header("Cookie", cookie)
        .header("Accept", "application/json")
        .send()
        .await
        .map_err(|e| format!("OpenCode Console 通信エラー: {e}"))?;

    if !orgs_resp.status().is_success() {
        return Err(format!(
            "OpenCode Console HTTP {}（再ログインしてください）",
            orgs_resp.status().as_u16()
        ));
    }

    let orgs_json = orgs_resp
        .json::<Value>()
        .await
        .map_err(|e| format!("Org情報解析失敗: {e}"))?;

    let org_list = orgs_json
        .as_array()
        .or_else(|| orgs_json.get("orgs").and_then(|x| x.as_array()))
        .or_else(|| orgs_json.get("workspaces").and_then(|x| x.as_array()))
        .cloned()
        .unwrap_or_default();

    let org_id = org_list
        .first()
        .and_then(|o| o.get("id").or_else(|| o.get("orgId")).and_then(|x| x.as_str()))
        .map(|s| s.to_string());

    let mut five_hour = None;
    let mut weekly = None;
    let mut extra = Vec::new();
    let mut plan = Some("OpenCode Console".to_string());

    if let Some(oid) = org_id {
        if let Ok(r) = client
            .get("https://opencode.ai/console/api/go/status")
            .header("Cookie", cookie)
            .header("x-org-id", &oid)
            .header("Accept", "application/json")
            .send()
            .await
        {
            if r.status().is_success() {
                if let Ok(v) = r.json::<Value>().await {
                    if let Some(w5) = v
                        .get("rolling5h")
                        .or_else(|| v.get("fiveHour"))
                        .and_then(|x| parse_opencode_go_window(x, "5時間枠", WindowKind::FiveHour))
                    {
                        five_hour = Some(w5);
                        plan = Some("OpenCode Go / Black".to_string());
                    }
                    if let Some(w7) = v
                        .get("weekly")
                        .and_then(|x| parse_opencode_go_window(x, "1週間枠", WindowKind::Weekly))
                    {
                        weekly = Some(w7);
                        plan = Some("OpenCode Go / Black".to_string());
                    }
                    if let Some(wm) = v
                        .get("monthly")
                        .and_then(|x| parse_opencode_go_window(x, "月間枠", WindowKind::Monthly))
                    {
                        extra.push(wm);
                    }
                }
            }
        }

        if let Ok(r) = client
            .get("https://opencode.ai/console/api/billing/status")
            .header("Cookie", cookie)
            .header("x-org-id", &oid)
            .header("Accept", "application/json")
            .send()
            .await
        {
            if r.status().is_success() {
                if let Ok(v) = r.json::<Value>().await {
                    if let Some(bal) = v
                        .get("balance")
                        .or_else(|| v.get("balanceDollars"))
                        .and_then(|x| x.as_f64())
                    {
                        let dollars = if bal > 1000.0 { bal / 100_000_000.0 } else { bal };
                        extra.push(make_value_window(
                            "Zen 残高",
                            WindowKind::Custom,
                            (dollars * 100.0).round() / 100.0,
                            None,
                            "USD",
                            None,
                        ));
                    }
                }
            }
        }
    }

    Ok((five_hour, weekly, extra, plan))
}

async fn fetch_opencode_go_with_key(
    client: &Client,
    api_key: &str,
) -> Result<(Option<QuotaWindow>, Option<QuotaWindow>, Vec<QuotaWindow>), String> {
    let resp = client
        .get("https://opencode.ai/zen/go/v1/usage")
        .header("Authorization", format!("Bearer {api_key}"))
        .header("Accept", "application/json")
        .send()
        .await
        .map_err(|e| format!("OpenCode API 通信エラー: {e}"))?;

    if !resp.status().is_success() {
        return Err(format!("OpenCode Go API HTTP {}", resp.status().as_u16()));
    }
    let v = resp
        .json::<Value>()
        .await
        .map_err(|e| format!("OpenCode レスポンス解析失敗: {e}"))?;

    let five_hour = v
        .get("rolling5h")
        .or_else(|| v.get("fiveHour"))
        .and_then(|x| parse_opencode_go_window(x, "5時間枠", WindowKind::FiveHour));
    let weekly = v
        .get("weekly")
        .and_then(|x| parse_opencode_go_window(x, "1週間枠", WindowKind::Weekly));
    let mut extra = Vec::new();
    if let Some(wm) = v
        .get("monthly")
        .and_then(|x| parse_opencode_go_window(x, "月間枠", WindowKind::Monthly))
    {
        extra.push(wm);
    }
    Ok((five_hour, weekly, extra))
}

fn scan_local_opencode(settings: &BuiltinProviderSettings) -> (Option<TokenBreakdown>, Vec<ModelQuota>, Option<String>) {
    if let Some(db_path) = find_opencode_db(settings) {
        if let Ok((b, m)) = read_opencode_sqlite(&db_path) {
            return (Some(b), m, Some(db_path.display().to_string()));
        }
    }
    if let Some(legacy) = find_opencode_legacy_storage() {
        let (b, m) = read_opencode_legacy_dir(&legacy);
        return (Some(b), m, Some(legacy.display().to_string()));
    }
    (None, Vec::new(), None)
}

pub async fn fetch(client: &Client, settings: &BuiltinProviderSettings) -> ProviderSnapshot {
    let now = Utc::now().to_rfc3339();
    let settings_cloned = settings.clone();
    let (local_tokens, models, local_path) =
        tokio::task::spawn_blocking(move || scan_local_opencode(&settings_cloned))
            .await
            .unwrap_or((None, Vec::new(), None));

    let b5 = settings.budget_5h_tokens.unwrap_or(5_000_000) as f64;
    let b7 = settings.budget_7d_tokens.unwrap_or(50_000_000) as f64;

    let mut five_hour = None;
    let mut weekly = None;
    let mut extra_windows = Vec::new();
    let mut plan = None;
    let mut status = ProviderStatus::NotConfigured;
    let mut source_label = "未接続（ログインボタンから OpenCode にサインイン可能）".to_string();
    let mut detected_path = local_path.clone();
    let mut error_message = None;

    // 1. Logged-in Web Console session cookie
    if let Some(sess) = auth::get_session("opencode") {
        if let Some(cookie) = sess.cookie_header {
            match fetch_opencode_console_with_cookie(client, &cookie).await {
                Ok((w5, w7, ex, pl)) => {
                    if w5.is_some() || w7.is_some() || !ex.is_empty() {
                        five_hour = w5;
                        weekly = w7;
                        extra_windows = ex;
                        plan = pl;
                        status = ProviderStatus::Connected;
                        source_label = "OpenCode Console ログインセッション".to_string();
                        detected_path = Some("アプリ内ログイン (opencode.ai/console)".to_string());
                    } else {
                        status = ProviderStatus::Connected;
                        plan = pl;
                        source_label = "OpenCode Console 接続済み（サブスク枠なし / ローカル併用）".to_string();
                        detected_path = Some("アプリ内ログイン (opencode.ai/console)".to_string());
                    }
                }
                Err(err) => {
                    error_message = Some(err);
                }
            }
        }
    }

    // 2. Local auth.json or configured API key
    if status != ProviderStatus::Connected {
        if let Some((api_key, key_path)) = find_opencode_auth_key(settings) {
            match fetch_opencode_go_with_key(client, &api_key).await {
                Ok((w5, w7, ex)) if w5.is_some() || w7.is_some() => {
                    five_hour = w5;
                    weekly = w7;
                    extra_windows = ex;
                    plan = Some("OpenCode Go / Zen".to_string());
                    status = ProviderStatus::Connected;
                    source_label = "OpenCode auth.json / Go API".to_string();
                    detected_path = Some(key_path);
                    error_message = None;
                }
                Ok(_) => {}
                Err(e) => {
                    if error_message.is_none() {
                        error_message = Some(e);
                    }
                }
            }
        }
    }

    // 3. Fallback / enrich with local SQLite token breakdown
    if let Some(ref toks) = local_tokens {
        if five_hour.is_none() {
            five_hour = Some(make_value_window(
                "5時間トークン",
                WindowKind::FiveHour,
                toks.window_5h_tokens as f64,
                Some(b5),
                "tokens",
                None,
            ));
        }
        if weekly.is_none() {
            weekly = Some(make_value_window(
                "1週間トークン",
                WindowKind::Weekly,
                toks.window_7d_tokens as f64,
                Some(b7),
                "tokens",
                None,
            ));
        }
        if status != ProviderStatus::Connected {
            status = ProviderStatus::LocalOnly;
            plan = Some("Local SQLite".to_string());
            source_label = "opencode.db ローカル集計".to_string();
        }
    } else if error_message.is_some() && status != ProviderStatus::Connected {
        status = ProviderStatus::Error;
    }

    ProviderSnapshot {
        id: "opencode".to_string(),
        name: "OpenCode".to_string(),
        short_name: "OPC".to_string(),
        category: ProviderCategory::Harness,
        accent_color: "#A855F7".to_string(),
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn test_extract_opencode_message_tokens() {
        let now = Utc::now();
        let cutoff_5h = now - Duration::hours(5);
        let cutoff_7d = now - Duration::days(7);
        let mut breakdown = TokenBreakdown::default();
        let mut cost = 0.0;
        let mut models = HashMap::new();

        let msg = json!({
            "providerID": "anthropic",
            "modelID": "claude-sonnet-4",
            "cost": 0.42,
            "tokens": {
                "input": 1000,
                "output": 250,
                "reasoning": 50,
                "cache": { "read": 500, "write": 100 }
            }
        });

        let ok = extract_message_tokens(
            &msg,
            now - Duration::hours(1),
            cutoff_5h,
            cutoff_7d,
            &mut breakdown,
            &mut cost,
            &mut models,
        );
        assert!(ok);
        assert_eq!(breakdown.window_5h_tokens, 1900);
        assert_eq!(breakdown.window_7d_tokens, 1900);
        assert_eq!(breakdown.cache_tokens_7d, 600);
        assert!((cost - 0.42).abs() < 1e-6);
        assert_eq!(models.get("anthropic/claude-sonnet-4"), Some(&1900));
    }

    #[test]
    fn test_parse_opencode_go_window() {
        let obj = json!({
            "usageDollars": 2.34,
            "limitDollars": 12.0,
            "usagePercent": 19.5,
            "resetInSec": 7200
        });
        let qw = parse_opencode_go_window(&obj, "5時間枠", WindowKind::FiveHour).unwrap();
        assert_eq!(qw.used_percent, Some(19.5));
        assert_eq!(qw.used_value, Some(2.34));
        assert_eq!(qw.limit_value, Some(12.0));
        assert_eq!(qw.unit, "USD");
    }
}

use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use tauri::{AppHandle, Emitter, Manager, Url, WebviewUrl, WebviewWindowBuilder};

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct StoredSession {
    #[serde(default)]
    pub cookie_header: Option<String>,
    #[serde(default)]
    pub access_token: Option<String>,
    #[serde(default)]
    pub refresh_token: Option<String>,
    #[serde(default)]
    pub extra_id: Option<String>,
    #[serde(default)]
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SessionStore {
    pub sessions: HashMap<String, StoredSession>,
}

pub fn sessions_path() -> PathBuf {
    let base = dirs::config_dir()
        .or_else(dirs::home_dir)
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("token-bar").join("sessions.json")
}

pub fn load_sessions() -> SessionStore {
    let path = sessions_path();
    if let Ok(raw) = fs::read_to_string(&path) {
        if let Ok(parsed) = serde_json::from_str::<SessionStore>(&raw) {
            return parsed;
        }
    }
    SessionStore::default()
}

pub fn save_sessions(store: &SessionStore) -> Result<(), String> {
    let path = sessions_path();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("Failed to create dir: {e}"))?;
    }
    let json = serde_json::to_string_pretty(store)
        .map_err(|e| format!("Failed to serialize sessions: {e}"))?;
    fs::write(&path, json).map_err(|e| format!("Failed to write sessions: {e}"))?;
    Ok(())
}

pub fn get_session(provider_id: &str) -> Option<StoredSession> {
    load_sessions().sessions.get(provider_id).cloned()
}

pub fn upsert_session(provider_id: &str, mut session: StoredSession) -> Result<(), String> {
    let mut store = load_sessions();
    session.updated_at = Utc::now().to_rfc3339();
    store.sessions.insert(provider_id.to_string(), session);
    save_sessions(&store)
}

pub fn remove_session(provider_id: &str) -> Result<(), String> {
    let mut store = load_sessions();
    store.sessions.remove(provider_id);
    save_sessions(&store)
}

pub fn list_logged_in_ids() -> Vec<String> {
    load_sessions().sessions.into_keys().collect()
}

struct LoginSpec {
    window_label: &'static str,
    title: &'static str,
    login_url: &'static str,
    cookie_urls: &'static [&'static str],
    required_cookie_names: &'static [&'static str],
}

fn login_spec_for(provider_id: &str) -> Option<LoginSpec> {
    match provider_id {
        "opencode" => Some(LoginSpec {
            window_label: "login-opencode",
            title: "OpenCode ログイン — TokenBar",
            login_url: "https://opencode.ai/console",
            cookie_urls: &[
                "https://opencode.ai/",
                "https://opencode.ai/console",
                "https://opencode.ai/auth",
            ],
            required_cookie_names: &["__Host-console_session", "auth", "opencode_session"],
        }),
        "claude" => Some(LoginSpec {
            window_label: "login-claude",
            title: "Claude ログイン — TokenBar",
            login_url: "https://claude.ai/login",
            cookie_urls: &["https://claude.ai/"],
            required_cookie_names: &["sessionKey"],
        }),
        "chatgpt" => Some(LoginSpec {
            window_label: "login-chatgpt",
            title: "ChatGPT ログイン — TokenBar",
            login_url: "https://chatgpt.com/",
            cookie_urls: &["https://chatgpt.com/"],
            required_cookie_names: &[
                "__Secure-next-auth.session-token",
                "__Secure-next-auth.session-token.0",
            ],
        }),
        "cursor" => Some(LoginSpec {
            window_label: "login-cursor",
            title: "Cursor ログイン — TokenBar",
            login_url: "https://cursor.com/dashboard",
            cookie_urls: &["https://cursor.com/", "https://www.cursor.com/"],
            required_cookie_names: &["WorkosCursorSessionToken"],
        }),
        "devin" => Some(LoginSpec {
            window_label: "login-devin",
            title: "Devin ログイン / APIキー取得 — TokenBar",
            login_url: "https://app.devin.ai/settings/api-keys",
            cookie_urls: &["https://app.devin.ai/"],
            required_cookie_names: &["__session", "session", "devin_session"],
        }),
        "gemini" => Some(LoginSpec {
            window_label: "login-gemini",
            title: "Gemini ログイン — TokenBar",
            login_url: "https://aistudio.google.com/",
            cookie_urls: &["https://aistudio.google.com/", "https://gemini.google.com/"],
            required_cookie_names: &["__Secure-1PSID", "SAPISID"],
        }),
        _ => None,
    }
}

fn collect_cookies_from_window(
    window: &tauri::WebviewWindow,
    urls: &[&str],
    required_names: &[&str],
) -> Option<(String, bool)> {
    let mut pairs: HashMap<String, String> = HashMap::new();
    for raw_url in urls {
        if let Ok(parsed) = Url::parse(raw_url) {
            if let Ok(cookies) = window.cookies_for_url(parsed) {
                for c in cookies {
                    pairs.insert(c.name().to_string(), c.value().to_string());
                }
            }
        }
    }
    if pairs.is_empty() {
        return None;
    }
    let has_required = required_names
        .iter()
        .any(|name| pairs.get(*name).map(|v| !v.is_empty()).unwrap_or(false));

    let mut sorted: Vec<(String, String)> = pairs.into_iter().collect();
    sorted.sort_by(|a, b| a.0.cmp(&b.0));
    let header = sorted
        .into_iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("; ");
    Some((header, has_required))
}

pub fn capture_from_open_window(app: &AppHandle, provider_id: &str) -> Result<bool, String> {
    let spec = login_spec_for(provider_id)
        .ok_or_else(|| format!("未対応のプロバイダーです: {provider_id}"))?;
    let Some(win) = app.get_webview_window(spec.window_label) else {
        return Err("ログインウィンドウが開いていません".to_string());
    };
    let Some((cookie_header, _has_req)) =
        collect_cookies_from_window(&win, spec.cookie_urls, spec.required_cookie_names)
    else {
        return Ok(false);
    };

    upsert_session(
        provider_id,
        StoredSession {
            cookie_header: Some(cookie_header),
            ..Default::default()
        },
    )?;
    let _ = win.close();
    let _ = app.emit("auth-completed", provider_id);
    Ok(true)
}

pub fn open_webview_login(app: &AppHandle, provider_id: &str) -> Result<String, String> {
    let spec = login_spec_for(provider_id)
        .ok_or_else(|| format!("このプロバイダーはWebログインに未対応です: {provider_id}"))?;

    if let Some(existing) = app.get_webview_window(spec.window_label) {
        let _ = existing.show();
        let _ = existing.set_focus();
        return Ok(spec.window_label.to_string());
    }

    let url = Url::parse(spec.login_url).map_err(|e| format!("Invalid URL: {e}"))?;
    let win = WebviewWindowBuilder::new(app, spec.window_label, WebviewUrl::External(url))
        .title(spec.title)
        .inner_size(980.0, 720.0)
        .center()
        .always_on_top(false)
        .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/135.0.0.0 Safari/537.36 Edg/135.0.0.0")
        .build()
        .map_err(|e| format!("ログインウィンドウの起動に失敗しました: {e}"))?;
    let _ = win.set_focus();

    // Background watcher: detect authentication cookies automatically and close window
    let app_clone = app.clone();
    let pid = provider_id.to_string();
    let label = spec.window_label.to_string();
    let cookie_urls: Vec<&'static str> = spec.cookie_urls.to_vec();
    let required_names: Vec<&'static str> = spec.required_cookie_names.to_vec();

    tauri::async_runtime::spawn(async move {
        // Initial delay so existing stale cookies don't prematurely close before user sees page
        tokio::time::sleep(std::time::Duration::from_secs(3)).await;
        for _ in 0..200 {
            tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
            let Some(win) = app_clone.get_webview_window(&label) else {
                break;
            };
            if let Some((cookie_header, has_required)) =
                collect_cookies_from_window(&win, &cookie_urls, &required_names)
            {
                if has_required {
                    let _ = upsert_session(
                        &pid,
                        StoredSession {
                            cookie_header: Some(cookie_header),
                            ..Default::default()
                        },
                    );
                    let _ = win.close();
                    let _ = app_clone.emit("auth-completed", &pid);
                    break;
                }
            }
        }
    });

    Ok(spec.window_label.to_string())
}

/// Launch interactive CLI login in a new PowerShell window for Gemini CLI (or OpenCode CLI)
/// so official OAuth credentials (~/.gemini/oauth_creds.json) are generated without manual typing.
pub fn launch_cli_login(app: &AppHandle, provider_id: &str) -> Result<String, String> {
    let (ps_script, watch_path, message) = match provider_id {
        "gemini" => {
            let path = dirs::home_dir()
                .map(|h| h.join(".gemini").join("antigravity-cli").join("settings.json"))
                .unwrap_or_else(|| PathBuf::from(".gemini/antigravity-cli/settings.json"));
            let cmd = "Write-Host '=== TokenBar: Gemini / Antigravity ログイン ===' -ForegroundColor Cyan; \
Write-Host '個人 Google AI Pro / Ultra アカウント対応の Antigravity CLI (agy) でログインします。' -ForegroundColor White; \
$agy = (Get-Command agy -ErrorAction SilentlyContinue).Source; \
if (-not $agy -and (Test-Path \"$env:LOCALAPPDATA\\agy\\bin\\agy.exe\")) { $agy = \"$env:LOCALAPPDATA\\agy\\bin\\agy.exe\" }; \
if ($agy) { \
  Write-Host 'agy を起動します。ブラウザでGoogleアカウントにログイン後、/usage が表示されれば完了です。' -ForegroundColor Green; \
  & $agy \
} else { \
  Write-Host 'agy が見つかりませんでした。Antigravity CLI (https://antigravity.google) を導入するか、ビジネスアカウントの方は gemini CLI をご利用ください。' -ForegroundColor Yellow; \
  Read-Host 'Enterで閉じる' \
}";
            (
                cmd,
                path,
                "Antigravity CLI (agy) のログイン画面を新しいウィンドウで開きました。Googleアカウント認証後に自動で5時間・1週間枠を取得します。",
            )
        }
        "opencode" => {
            let path = dirs::home_dir()
                .map(|h| h.join(".local").join("share").join("opencode").join("auth.json"))
                .unwrap_or_else(|| PathBuf::from("auth.json"));
            let cmd = "Write-Host '=== TokenBar: OpenCode CLI ログイン ===' -ForegroundColor Magenta; if (Get-Command opencode -ErrorAction SilentlyContinue) { opencode auth login } else { Write-Host 'opencode コマンドが見つかりません。代わりに TokenBar の「Webログイン」から OpenCode Console にサインインしてください。' -ForegroundColor Yellow; Read-Host 'Enterで閉じる' }";
            (
                cmd,
                path,
                "OpenCode CLI のログインウィンドウを開きました。",
            )
        }
        _ => return Err(format!("CLIログイン未対応: {provider_id}")),
    };

    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;
        std::process::Command::new("powershell.exe")
            .args(["-NoExit", "-ExecutionPolicy", "Bypass", "-Command", ps_script])
            .creation_flags(CREATE_NEW_CONSOLE)
            .spawn()
            .map_err(|e| format!("PowerShell 起動に失敗しました: {e}"))?;
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = ps_script;
        return Err("CLIログイン自動起動は現在Windowsのみ対応しています".to_string());
    }

    // Watch credential file modification for 5 minutes and auto-trigger refresh
    let app_clone = app.clone();
    let pid = provider_id.to_string();
    let initial_mtime = fs::metadata(&watch_path).and_then(|m| m.modified()).ok();

    tauri::async_runtime::spawn(async move {
        for _ in 0..150 {
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
            let current_mtime = fs::metadata(&watch_path).and_then(|m| m.modified()).ok();
            if current_mtime.is_some() && current_mtime != initial_mtime {
                let _ = app_clone.emit("auth-completed", &pid);
                break;
            }
        }
    });

    Ok(message.to_string())
}

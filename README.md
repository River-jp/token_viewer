# TokenBar — AI Agent 5h / Weekly Quota Monitor

Windows タスクバー常駐・超軽量な **Tauri v2 (Rust) + React** デスクトップアプリです。
Claude・ChatGPT (Codex)・Gemini の **5時間制限 / 1週間制限 / トークン消費量** に加え、OpenCode・Devin・Cursor・GitHub Copilot や任意のカスタムハーネスを一元監視できます。

## 主な機能

- **タスクバー常駐（システムトレイ ＋ ミニバー）**
  - システムトレイ常駐＋ホバーツールチップでサマリー表示
  - タスクバー付近に常時表示できる軽量フローティング「ミニバー」（ON/OFF切替・ドラッグ位置保存・自動リサイズ）
  - トレイアイコンまたはミニバーをクリックすると詳細ポップアップを展開
- **ローカル認証・ログの自動検出**
  - **Claude**: `~/.claude/.credentials.json` (`CLAUDE_CODE_OAUTH_TOKEN`) から OAuth 使用率（5h / 7d / Opus / Sonnet）を取得 ＋ `~/.claude/projects/**/*.jsonl` から実トークン消費量を集計
  - **ChatGPT / Codex**: `~/.codex/auth.json` から `chatgpt.com/backend-api/wham/usage`（5h / 7d）を取得 ＋ `~/.codex/sessions/**/*.jsonl` からトークン消費量＆オフラインフォールバック集計
  - **Gemini**: `~/.gemini/oauth_creds.json` から `cloudcode-pa.googleapis.com` (`loadCodeAssist` / `retrieveUserQuota`) でモデル別クォータを取得 ＋ ローカルチャットログ集計
  - **OpenCode**: `opencode.db` (SQLite) およびレガシー `storage/message` から 5h / 7d トークン消費量・モデル別内訳・概算コストを集計
  - **Devin**: `DEVIN_API_KEY`（または設定画面のAPIキー）から Consumption API / Sessions API で ACU・セッション数を集計
  - **Cursor**: `%APPDATA%\Cursor\User\globalStorage\state.vscdb` または `WorkosCursorSessionToken` からサイクル使用率を取得
  - **GitHub Copilot**: `github-copilot/apps.json` / `hosts.json` / `GH_TOKEN` から `api.github.com/copilot_internal/user` の Premium Requests / Chat / Completions クォータを取得
- **カスタムハーネス / プラグイン拡張**
  - 設定画面（または `%APPDATA%\token-bar\config.json`）から、任意の **HTTP JSON API**・**ローカル JSONL ログ**・**手動トラッカー** を追加可能

## 開発・ビルド

前提条件: Node.js + pnpm + Rust (rustup) + Visual Studio Build Tools (C++)

```powershell
pnpm install
pnpm tauri dev
```

リリースビルド（インストーラー・単体 `.exe` 生成）:

```powershell
pnpm tauri build
```

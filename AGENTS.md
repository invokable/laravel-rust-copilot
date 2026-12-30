# AGENTS.md

Laravel for Rust 向けに、公式Copilot SDK（Rust版、`copilot-sdk`）を基盤としてGitHub CopilotをAIテキストプロバイダーとして登録するcrateです。対象はLaravel Rust 0.7.0で、テキスト生成のみを提供します。Go版（invokable/laravel-go-copilot）が分類まで対応した完成形であり、**設計判断・エラー変換・環境変数名の正はGo版**です。Rust版はGo版に合わせます。

## まず読むもの

- スキル: [.agents/skills/developing-laravel-rust-packages/SKILL.md](.agents/skills/developing-laravel-rust-packages/SKILL.md)。フレームワークAPIを使う前に必ず読み、案内に従って同梱ドキュメント（依存バージョンと一致する公式ガイド一式）を探すこと。依存パッケージのソースコードを直接読むのは、ドキュメントで確認できない場合の最後の手段とする。
- 主に読むガイド: 同梱ドキュメントの `ai.md`（あわせて `packages.md`、`configuration.md`、`testing.md`）。プロバイダーの仕組み、モデルティア、ツール、ストリーミングはここが正。日本語版は https://kawax.biz/jp/rust/ai 。食い違ったら同梱版が正。
- Go版リポジトリ: invokable/laravel-go-copilot。設計判断・エラー変換・環境変数名はGo版が完成形の正なので、迷ったらGo版の実装とREADME・AGENTS.mdを確認してください。
- 既存コード: `src/` 配下（登録・環境変数、テキストプロバイダー実装、SDKラッパー、履歴・ツール変換、エラー変換）。

## 設計の前提（変える場合は理由をPR本文に書く）

- 登録は2段階です。(1) `CopilotServiceProvider` を providers に追加し、(2) `Ai` 設定に `add_provider("copilot", laravel_rust_copilot::provider_config())` を追加します。`provider_config()` はティアモデル込みの `CustomProvider` を返します。選択は `AI_PROVIDER=copilot` で、アプリ側で同名ドライバーを登録すれば置き換え可能です。
- 1ステップ＝使い捨てセッション。Laravel側ループが履歴を毎回渡す前提に合わせ、セッションに状態を持たせません。履歴は毎ステップ渡します。
- セッションは `ClientMode::Empty` ＋カスタムツールのみ。組み込みツールをモデルに公開しません。
- ツール呼び出しは捕捉のみで、実行・承認はLaravel側ループに一本化します。セッション内でツールを実行しません。
- 接続方式の既定は `stdio`（子プロセス、クラッシュ隔離あり）。`inprocess` と `tcp` は選択肢として残します。
- Classificationは未対応です。Laravel Rust側に外部実装用のtraitが公開されておらず（`pub(crate)`）、登録先がないためです。独自の分類APIも提供しません（下記ルール参照）。
- 公式SDKへの依存が本体なので、既存パッケージの「新しい外部依存は原則追加しない」の例外です。SDKのバージョン追随は明示ピンで上げます（現在 `copilot-sdk = "=2.0.16"`）。

## 構成

- crate名は `laravel-rust-copilot`。featureはなく、単一構成です。
- 公開APIの中心は `CopilotServiceProvider`（`with_options` でコードOptionを受け取る）、`CopilotOptions` builder、`provider_config()` です。

## 環境変数

- 接頭辞は `COPILOT_` です。コードOption（`CopilotOptions` builder、`CopilotServiceProvider::with_options`）が環境変数より優先します。
- `COPILOT_GITHUB_TOKEN`: 明示的なGitHubトークン。既定はambient認証（`GH_TOKEN` / `GITHUB_TOKEN` / CLIログイン / `gh auth`）。
- `COPILOT_MODEL`（既定 `auto`）、`COPILOT_MODEL_CHEAPEST`（既定 `gpt-6-luna`）、`COPILOT_MODEL_SMARTEST`（既定 `gpt-6.2-astra`）: ティアモデル。
- `COPILOT_CONNECTION`（既定 `stdio`、`stdio` / `inprocess` / `tcp`）。
- `COPILOT_BASE_DIRECTORY`: ランタイムのセッション状態ディレクトリ。既定はOS一時ディレクトリ配下の `laravel-rust-copilot`。
- `COPILOT_TCP_HOST`（既定 `127.0.0.1`）/ `COPILOT_TCP_PORT`: `tcp` 接続先。
- `COPILOT_CLI_PATH`: ランタイム実行ファイル（SDKが読む）。既定は同梱ランタイム。
- READMEの表と揃えること。認証情報の値をログ・テスト・PR本文に出さないこと。

## テスト

Rust stable で、CIと同じコマンドを通すこと:

```shell
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

単体テストはfake runnerで書き、CIでクレジットを消費しません。実Copilot接続テストは `#[ignore]` で分離し、手動実行のみです（`cargo test -- --ignored`、最安モデル、短いプロンプト）。実行前にクレジット消費の確認を取ること。

## ルール

- 変更はこのリポジトリ内のみ。
- バージョン（`Cargo.toml` の `version`）を上げない。リリースは別途確認してから行う。
- 分類の独自APIを作らない。Laravel Rust側で分類traitが公開されるまでは未対応のままにし、公開されたらGo版に合わせて実装する。
- SDKバージョンは明示ピン（`=x.y.z`）で追随する。勝手に緩めたり、確認なく上げたりしない。
- 認証情報の値を出さない（ログ・テスト・PR本文・コミットメッセージ）。
- 既存の挙動を変えない。必要な場合は理由をPR本文に書く。

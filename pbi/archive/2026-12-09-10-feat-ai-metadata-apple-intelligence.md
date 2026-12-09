# PBI: AIメタデータ提案・リネーム支援（Apple Intelligence FoundationModels + ヒューリスティックフォールバック）

## ユーザーストーリー
スキャンPDFを整理するユーザーとして、OCR抽出テキスト（または既存テキスト層）から内容に即したファイル名案・書類カテゴリ・要約を端末内完結で提案・適用したい、なぜなら外部クラウドへデータを一切送らずに「scan_001.pdf」のような意味不明なファイル名を整理・把握したいから

## 優先度
- 順位: 03 / 05（`2026-12-09-10`）
- RICEスコア: 4.0（Reach=7 / Impact=2 / Confidence=0.85 / Effort=3）
- 根拠: PBI-08の抽出テキストを活用して整理ワークフローを完結させるオンデバイスAIスライス（AC-5達成）。次順位のOpenAI互換プロバイダ（PBI-11）の共通トレイト・リネーム安全基盤にもなるため先に着手する

## ビジネス価値
- Apple Silicon + 対応macOSではオンデバイス基盤モデル（`FoundationModels`）で高精度な命名・分類・要約が得られ、非対応環境（Windows / Linux / Intel Mac / Apple Intelligenceオフ）でもエラー停止せずヒューリスティック提案が即座に返る
- 測定方法: 対応環境・非対応環境の双方で `{ suggested_filename, category, summary, provider_used }` が返り、`--apply-rename` 指定時も元PDFを一切破壊せず安全に出力ファイル名へ反映されること

## BDD受け入れシナリオ

```gherkin
Scenario: 対応環境でオンデバイスAIによるファイル名・カテゴリ・要約を提案し出力名に適用できる
  Given 日本語の請求書または書籍スキャンPDFが存在する
  When `pdfukei scan001.pdf --ocr --suggest-metadata --apply-rename --format json` を実行する
  Then 外部通信を一切行わずにファイル名案・カテゴリ・要約と `provider_used` がJSON出力され、元の `scan001.pdf` は無変更のままサニタイズされた提案ファイル名で分割・OCR済みPDFが出力される

Scenario: Apple Intelligence非対応または無効な環境でもエラー停止せずフォールバック提案を返す
  Given Apple Intelligenceが無効または非対応OS（Windows / Linux / Intel Mac / 古いmacOS）の環境である
  When `--ai-provider auto`（既定）で `--suggest-metadata` を実行する
  Then クラッシュや即死エラーにならず内蔵ヒューリスティックへ自動フォールバックし、`provider_used: "heuristic"` と `fallback_reason` 付きでファイル名案・カテゴリ・要約を返す
```

## 受け入れ基準
- [x] `MetadataAdvisor` トレイトと `MetadataSuggestion`（`suggested_filename`, `category`, `summary`, `provider_used`, `fallback_reason`）がコアに実装されている
- [x] `macOS aarch64` かつ `build.rs` が macOS 26+ SDK（`FoundationModels`）と `swiftc` を検出した環境でのみ極小 Swift FFI ブリッジ（`-weak_framework FoundationModels` + `@available(macOS 26.0, *)`）を組み込み、古いXcode・Intel Mac・Linux・Windows・`crates.io` ビルドではSwift無しで単一バイナリビルドが通る
- [x] `--ai-provider <auto|apple|heuristic>`（既定 `auto`）が動作し、`auto` 時は利用不可・ガードレール拒否・長文エラー時に内蔵ヒューリスティック（見出し＋日付抽出による命名、定型語彙によるカテゴリ分類、先頭文抽出要約）へ自動フォールバックする（AC-5）
- [x] `--ai-provider auto` / `apple` / `heuristic` のいずれも外部ネットワーク通信を一切行わない
- [x] 長文PDFでもプロバイダのコンテキスト上限を超えないよう、先頭ページ・大見出し行・日付/金額行を優先サンプリング（約4,000文字上限）して入力する
- [x] `--apply-rename` 未指定時はファイル名を変更せず提案のみ返し、指定時も**元の入力PDFは絶対にリネームせず**出力PDFのファイル名のみをOS禁止文字サニタイズ＋既存の `ensure_writable_output`（上書きガード）経由で決定する（AC-4）
- [x] `make ci` が全パスする

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- CLI `--suggest-metadata --format json` で提案JSONフィールド一式が返ることの検証
- CLI `--suggest-metadata --apply-rename` で出力ファイル名がサニタイズされた提案名になり、元入力PDFがそのまま残ること、および同名既存ファイルがある時に `--force` 無しで上書き拒否されることの検証

### 統合テスト
- モック `FoundationModels` ブリッジ（成功／利用不可／推論エラー）に対する `auto` フォールバック遷移テスト
- 長文（100ページ相当のテキスト）入力時のコンテキストサンプリング切り詰め統合テスト

### 単体テスト
- ヒューリスティックエンジンの日付抽出（`2026年12月9日`、`2026/12/09`、`令和8年...`）・カテゴリ判定（請求書・領収書・契約書・試験/教材・書籍/論文・その他）・要約切り出しテスト
- ファイル名サニタイズ（`/ \ : * ? " < > |`、制御文字、末尾ドット/空白、Windows予約名 `CON`/`NUL` 等、空文字時のフォールバック名、最大文字数制限）の境界値テスト

## 実装アプローチ
- **Outside-In**: CLI `--suggest-metadata` / `--apply-rename` のE2Eテストから開始し、`MetadataAdvisor` トレイト→ヒューリスティック実装→macOS条件付きSwiftブリッジの順にTDDで積み上げる
- **Red-Green-Refactor**: OS非依存の純粋Rustロジック（サンプリング・ヒューリスティック・サニタイザ）を100%単体テストで固め、Swift FFI境界は薄いC ABI JSONラッパーに限定する

## 見積もり
8 SP（要チームでの見積もり）

## 技術的考慮事項
- 依存関係: PBI-08（OCRテキスト抽出）に依存。なお既存テキスト層があるボーンデジタルPDFに対しては `--ocr` 無しで `--suggest-metadata` 単独でも既存テキストを抽出して動作できるようにすると利便性が高い
- テスタビリティ: CIのLinux/WindowsランナーやmacOS 26未満のランナーでも全自動テストが走るよう、フォールバック制御ロジック自体はSwiftブリッジをトレイトモック化して3 OS共通でテストする
- 非機能要件: `crates.io` パッケージ（`cargo package --list`）にSwiftブリッジソースを含める場合、`Cargo.toml` の `exclude` 設定と矛盾しないこと（`cargo publish --dry-run` 相当で検証可能）

## 実装者向け注記

### 現状コードの確認
```bash
# 既存の出力先解決と上書きガード（ensure_writable_output）を確認
grep -rn "ensure_writable_output\|resolved_output_path" src/cli.rs gui/src-tauri/src/main.rs
# Cargo.toml の exclude 設定を確認
cat Cargo.toml
```

調査済み事実: `src/cli.rs` に出力パス解決と原本保護・既存ファイル上書き拒否を行う `ensure_writable_output` が集約されている（構造クリーンアップC1で統一済み）。`--apply-rename` で生成した出力パスも必ずこの同一関数を通すこと。

### 実装手順
1. `--suggest-metadata`, `--apply-rename`, `--ai-provider` のCLI E2E失敗テストを作成
2. ファイル名サニタイザ・テキストサンプラー・内蔵ヒューリスティック（`src/ai/heuristic.rs`）を単体テスト駆動で実装
3. `MetadataAdvisor` トレイトと `auto` フォールバック解決器（`src/ai/mod.rs`）を実装
4. `build.rs`（macOS 26+ SDK自動検出＋Weak Link）と `src/ai/apple.rs` + 極小Swiftブリッジを実装（SDK未検出時は安全にスタブへフォールバック）
5. `--apply-rename` と `ensure_writable_output` を接続し、ドキュメント更新後に `make ci` を通す

### 落とし穴
- LLMやOCR見出しには改行・スラッシュ（`2026/12/09 請求書`）・コロン・極端に長い文字列が含まれるため、サニタイズ無しでパス結合するとサブディレクトリ誤認やパストラバーサル（`..`）の原因になる。必ず単一ファイル名コンポーネントとして無害化すること
- バッチ実行（複数入力）で `--apply-rename` を使うと、似た書類2件に同一の提案ファイル名が付いて衝突する可能性がある。既存ファイルまたは同一バッチ内衝突時は上書きせず連番サフィックス（`_2` 等）または上書きガード規則を明確に定義してテストすること
- `build.rs` が `swiftc` 無し環境で `panic!` すると Linux / Windows / 古い macOS でのビルドが全滅する。SDK未検出はエラーではなく「機能無効（ヒューリスティックへフォールバック）」として正常ビルドさせること

## Definition of Done
- [x] 全BDDシナリオが自動テストとして実装されパスする
- [x] Linux / Windows / macOS（SDK有無両方）でビルドが壊れないことが確認されている（PR #30 CI 3/3 green）
- [x] `make ci` が全パスする
- [x] コードレビュー・リファクタリング完了
- [x] ドキュメント更新済み（`README.md`・`docs/cli.html`・`docs/en/cli.html`・`CHANGELOG.md`）

# PBI: CLI/GUI の実行パイプラインと AI 提案解決を core に寄せ、重複をなくす

優先度: 順位4 / RICE 3.2（Reach 8 × Impact 2 × Conf 0.8 / Effort 4）
依存: 02（計測の明示値化）、03（DTO 一本化）の後

## ユーザーストーリー

保守担当として、CLI と GUI で分割→OCR→透明テキスト埋め込み→AI メタデータ→保存の順序や検証を 1 つの実装から使いたい。なぜなら今は同じ処理が両方に手書きされ、片方だけ検証が抜ける・挙動がずれるからだ。

## 背景

- CLI 側は `src/main.rs` に `resolve_suggestion`（:251）、`resolve_real_output`（:299）、`split_and_extract_ocr`（:544）、`embed_and_save`（:570）を持ち、単体実行（:117）とバッチ実行（:349）の dry-run 分岐（:126-165 と :366-396）もほぼ同じコードを二重に持つ。
- GUI 側は `gui/src-tauri/src/main.rs` の `process_single_file`（:917）と `suggest_metadata_impl`（:1249）で同じ「読み込み→分割→OCR→テキスト層→文脈抽出→AI 提案→保存」を個別に組み立てる。OpenAI 互換の設定・リトライなしの呼び出し・ヒューリスティック補正の分岐も `src/main.rs:258-283`、`gui/src-tauri/src/main.rs:1039-1060`、`:1347-1371` の 3 箇所に重複する。
- GUI の `process_batch`（`gui/src-tauri/src/main.rs:674`）は CLI が持つ重複入力検証（`src/main.rs:355-357`、`src/cli.rs:247`）を呼んでいない。フロントエンドの完全一致重複は防ぐが、symlink・相対パス差などの実体同一入力は素通りする。
- 結果として、計測記録の記録漏れ（PBI 02 の汚染 bug と同根）、エラー文言の差、検証差が起きやすい。

## BDD 受け入れシナリオ

```gherkin
Scenario: GUI バッチも CLI と同じ重複入力を拒否する
  Given 同じ実体を指す symlink と元ファイルを GUI のバッチに渡す
  When  バッチを実行する
  Then  CLI と同じ重複入力エラーで拒否され、どちらのファイルも処理されない

Scenario: AI メタデータ提案の解決が CLI/GUI で同じ規則を使う
  Given 同じ文脈とプロバイダ設定がある
  When  CLI と GUI が提案を解決する
  Then  どちらも同じ core 関数を通り、openai-compat では同じ設定検証と補正規則が適用される

Scenario: dry-run の判定結果が単体実行とバッチ実行で一致する
  Given 同じ PDF を単体の --dry-run と複数入力バッチの --dry-run で処理する
  When  出力された検査結果・OCR・メタデータを比較する
  Then  同じ core の検査ヘルパーを通り、内容が一致する
```

## 受け入れ基準

- [ ] AI 提案解決（OpenAI 互換設定構築・advisor 生成・ヒューリスティック補正）を core の単一関数に集約し、CLI と GUI の 3 箇所がそれを使う
- [ ] 分割→OCR（進捗コールバック対応）→透明テキスト埋め込み→メタデータ埋め込み→保存の共通手順を core のヘルパーに集約し、CLI の単体/バッチと GUI の `process_single_file` / `suggest_metadata_impl` が同じヘルパーを使う
- [ ] CLI の `run_single` / `run_batch` の dry-run 検査ブロックを共通関数に統合し、挙動を変えない
- [ ] 重複入力検証を core の共有関数にし、CLI と GUI のバッチがどちらも使う。symlink 同一入力の回帰テストを GUI 側にも追加する
- [ ] 既存の CLI JSON・テキスト出力・GUI イベント・エラー文言が変わらない
- [ ] `make ci` が通る

## テスト戦略

- 統合テスト: dry-run 単体/バッチの結果一致、重複入力（symlink）拒否を CLI と GUI バックエンド関数で確認。
- 単体テスト: core の提案解決ヘルパーのプロバイダ別分岐と補正適用。
- 既存の `load_analyze_parity` / `output_policy_unification` / `e2e_*` を維持。

## 見積もり

4 SP

## 技術的考慮事項

- GUI の進捗イベントはフロントエンド固有なのでコールバックとして渡し、core はイベント名や文言を知らない。
- 出力パス解決・`--apply-rename` の承認/拒否はフロントエンド固有条件があるため、core には「保存と埋め込みの共通化」までを持たせ、名前決定は各フロントエンドに残す。
- 純 Rust・外部 PDF ライブラリ禁止の不変条件を守る。

## Definition of Done

- [ ] 全 BDD シナリオが自動テストとして実装されパスする
- [ ] 受け入れ基準の全項目を満たす
- [ ] コードレビュー完了
- [ ] `make ci` が通る

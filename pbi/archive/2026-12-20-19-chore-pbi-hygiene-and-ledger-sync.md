# PBI (Chore): PBI-01〜10 完了分のアーカイブ・絶対リンク相対化・台帳同期

## ユーザーストーリー
開発者・査読者として、`main` に取り込み済みの PBI-01〜10 のチェック状態とアーカイブ先・リンク・親台帳を最新状態に揃えたい、なぜなら未アーカイブの完了 PBI・全未チェックの受け入れ基準・ローカル環境依存の `file:///Users/...` リンクが残ると、残タスクの誤認やリンク切れ、査読コストの増大を招くから

## 優先度
- 順位: ぼやけスキャン可読化ラウンド 2 番目（独立ドキュメント衛生タスク。PR #116 / PBI-14 / PBI-18 と並行可）
- RICE スコア: 5.7（Reach=6 / Impact=1.0 / Confidence=0.95 / Effort=1.0）
- 根拠: コード変更ゼロ・低工数（1 SP）でバックログの信頼性を回復し、後続の PBI-15〜18 査読・運用ミスを防ぐ。台帳は [2026-12-20-00-backlog-blurry-scan-readability.md](../2026-12-20-00-backlog-blurry-scan-readability.md)。

## ビジネス価値
- 「何が未実装で、何が `main` 実装済みか」を `pbi/` 直下だけで正確に判別できるようになる
- ローカル固有パス（`file:///Users/...`）を除去し、GitHub 上や他開発者環境でもリンクが正しく機能する
- 測定方法: 対象ファイルのリンク解決チェック・`file:///Users/` 出現 0 件確認・`RUSTC_WRAPPER="" make ci` 全緑

## BDD受け入れシナリオ

```gherkin
Scenario: main 実装済みの PBI-01〜10 が検証の上アーカイブされる
  Given pbi/2026-12-19-01..10 が main（PR #110, #112〜#115）で実装済みだが pbi/ 直下に残っている
  When  各 PBI の受け入れ基準・DoD を既存実装とテストに照合し、完了済みを pbi/archive/ へ移動する
  Then  チェック状態が事実と一致し、2026-12-19-07-figure-protection-spike-results.md を含む相対リンクが切れていない

Scenario: ローカル絶対リンクが除去され、親台帳が同期される
  Given pbi/2026-12-19-07..10 およびマージ済みの設計書に file:///Users/... の絶対リンクがある
  When  リポジトリ相対リンクへ置換し、pbi/2026-12-05-00-backlog.md に 2026-12-19 ラウンド完了記録と 2026-12-20 台帳リンクを反映する
  Then  pbi/ および docs/ の Markdown に file:///Users/ が残っておらず、すべての相対リンクが実在ファイルへ解決する
```

## 受け入れ基準
- [x] **完了確認とアーカイブ（`pbi/2026-12-19-01..10`）**:
  - `pbi/2026-12-19-01..06`（PR #110、全チェック未更新）の受け入れ基準・DoD を `main` の実装・テストと照合して事実ベースで更新する（未達項目が見つかった場合は無理にチェックせず別課題として切り出す）
  - 完了確認できた `pbi/2026-12-19-01..10`（および必要に応じて `2026-12-19-00-backlog-top-bottom-split.md` の状態記述）を `pbi/archive/` へ移動し、`2026-12-19-07-figure-protection-spike-results.md` 等の参照元相対リンクを更新する
- [x] **ローカル絶対リンクの相対化**:
  - `pbi/2026-12-19-07..10`（移動後の `pbi/archive/` を含む）と `pbi/2026-12-19-07-figure-protection-spike-results.md` にある `file:///Users/...` リンクをリポジトリ相対リンクへ置換する
  - `feat/preview-compare-slider`（PBI-14）がマージ済みの場合、その設計書 L4 の `file:///Users/...` も相対化する（未マージ時は別ブランチ作業で対応する旨をメモに残す）→ 2026-12-20 時点で未マージのため [2026-12-05-00-backlog.md](../2026-12-05-00-backlog.md) に引き継ぎを記録済み
- [x] **親台帳の同期**:
  - `pbi/2026-12-05-00-backlog.md` に 2026-12-19 ラウンド（PBI-01〜10）のアーカイブ記録と、`2026-12-20-00-backlog-blurry-scan-readability.md` への導線を追記する
- [x] **孤立メモの処遇記録**:
  - `feat/ocr-retypeset-experimental`（PR #117）がマージまたはクローズされた際、`pbi/2026-12-19-12-scan-enhancement-advice-review.md` の処遇（参考メモとして保持またはアーカイブ）を台帳に記録する → PR #117 未マージ・メモ未収録の現状と引継ぎを [2026-12-05-00-backlog.md](../2026-12-05-00-backlog.md) に記録済み
- [x] **品質ゲート・非変更制約**:
  - `src/`・`gui/`・`Cargo.toml`・`tests/` は変更しない
  - `pbi/` および `docs/` の編集対象に `file:///Users/` が 0 件で、相対リンク切れが 0 件である
  - `RUSTC_WRAPPER="" make ci` が全緑で通る

## テスト戦略（t_wadaスタイル）
- ドキュメント・台帳整備タスクのため製品テスト追加は不要。
- 機械検証として、(1) 対象 Markdown 内の `file:///Users/` 検索 0 件、(2) 相対 Markdown リンクの実在解決スクリプト通過、(3) `git diff --stat` でコード未変更確認、(4) `RUSTC_WRAPPER="" make ci`（`docs_site` 等の既存ガード含む）全緑を確認する。

## 見積もり
1 SP（要チームでの見積もり）

## 技術的考慮事項
- **依存関係**: なし（ただし他ブランチと競合しないよう `main` ベースの新規 PR で行うこと。PR #117 や `feat/preview-compare-slider` 上のファイルは未マージの間は触らない）。
- **既存規約**: 結果メモ（`2026-12-19-07-figure-protection-spike-results.md`）は過去事例（`2026-12-15-01-redact-hidden-spike-results.md` / `2026-12-18-30-dewarp-spike-results.md`）と同様に `pbi/` 直下に残し、PBI 本体のみ `pbi/archive/` へ移動する。

## 実装手順
1. `main` ベースで作業ブランチを切り、`pbi/2026-12-19-01..10` の実装・テスト存在状況を `git log` / テスト名で確認する
2. 完了済み項目のチェックボックスを更新し、`pbi/2026-12-19-01..10` を `pbi/archive/` へ移動する
3. 移動ファイル・結果メモ・台帳内の `file:///Users/...` を相対パスへ置換し、切れた相対リンクを修正する
4. `pbi/2026-12-05-00-backlog.md` を更新し、リンク解決チェックと `file:///Users/` 0 件チェックおよび `RUSTC_WRAPPER="" make ci` を実行する

## 落とし穴
- **未達項目の誤チェック**: `pbi/2026-12-19-01..06` は一括実装 PR #110 由来の可能性があるため、実コード・テストを確認せずに全項目を `[x]` にしないこと。
- **他ブランチ競合**: `docs/blurry-scan-readability-pbi` や `feat/preview-compare-slider`・`feat/ocr-retypeset-experimental` の編集対象ファイルは本 PBI の PR で上書きしないこと。
- **アーカイブ時のリンク深さ**: `pbi/` → `pbi/archive/` への移動で相対パスの `../` が 1 段増えるため、移動後に必ず全リンクを機械検証すること。

## Definition of Done
- [x] `pbi/2026-12-19-01..10` の照合・チェック更新・アーカイブ移動が完了している
- [x] 対象 Markdown 内の `file:///Users/` が 0 件、相対リンク切れが 0 件
- [x] `pbi/2026-12-05-00-backlog.md` が同期済み
- [x] `src/`・`gui/`・`Cargo.toml`・`tests/` 未変更、`RUSTC_WRAPPER="" make ci` が全緑で通る

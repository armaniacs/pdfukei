# PBI: GUI 専用設定とコア清書オプション境界を分離する

> ステータス: **DONE**（2026-12-26 大局的コード改善ラウンド C3・`RUSTC_WRAPPER="" make ci` 752 tests green・`make e2e-app` green）

## ユーザーストーリー
GUI と CLI の両方を保守する開発者として、GUI だけの設定（投機実行 ON/OFF）がコアの清書オプション JSON に混ざらず、型・テストで境界が守られてほしい、なぜなら現在は JS が `options.clean.speculativeBackground` を Rust へ送っており、Rust の `GuiCleanOptions` は未知フィールドを黙って無視するため、境界の破れに気づけないから

## 優先度
- 順位: 4。RICE 2.40（Reach=8 / Impact=1 / Confidence=0.90 / Effort=3.0）
- 問題: `CLEAN_OPTION_FIELDS` と `state.options.clean` に GUI 専用 `speculativeBackground` が同居し、`toCleanBackendPayload` 経由で Rust `GuiCleanOptions` へ送られるが、コアに対応フィールドはない。`GuiCleanOptions` / `GuiSplitOptions` は `deny_unknown_fields` がないため黙って捨てられる。

## ビジネス価値
- GUI 専用設定を `state.aiSettings` 等の GUI 設定領域（または専用 `state.guiPreferences`）へ移し、清書オプションのスキーマ・シグネチャ・バックエンド送信から除外する
- Rust 側 DTO の境界を明示し、GUI が送るフィールドと Rust が受けるフィールドの一致をテストで固定する
- 永続化設定の後方互換（既存 `speculativeBackground` 保存値を読み込み、<code>options.clean</code> から移行）を維持する

## 受け入れ基準
- [x] `CLEAN_OPTION_FIELDS` / `DEFAULT_CLEAN_OPTIONS` から `speculativeBackground` を除外し、GUI 専用設定として保存・復元する（既存保存値は移行読み込み）
- [x] `GuiCleanOptions` へ送る payload（`toCleanBackendPayload`・`inspect_pdf_file` 等）に GUI 専用キーが含まれない
- [x] Rust `GuiCleanOptions` / `GuiCleanPageOverride` に `#[serde(deny_unknown_fields)]` を適用するか、境界逸脱を検出する仕組みを追加する（既存フロント送信フィールドとの一致をテストで確認）
- [x] JS↔Rust の清書フィールド一致ガードテスト（Node または Rust）を追加する
- [x] 投機実行 ON/OFF の既存挙動（10 秒デバウンス、OFF 時のキャンセル、再 ON 時のスケジュール）は不変
- [x] `RUSTC_WRAPPER="" make ci` と `make e2e-app` が全緑

## テスト戦略
- `gui/tests/settings.test.mjs` / `speculative.test.mjs` / `sidebar_ux.test.mjs` の更新
- Rust バックエンドテストで未知フィールド拒否または DTO フィールド一致を検証

## Definition of Done
- [x] 受け入れ基準を満たし、テストが追加されている
- [x] `RUSTC_WRAPPER="" make ci` と `make e2e-app` が全緑
- [x] 完了後 `pbi/archive/` へアーカイブし台帳・INDEX を更新

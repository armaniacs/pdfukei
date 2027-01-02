# PBI-2027-01-02-05: Rust ↔ Swift ↔ JS 3 者 `AppleErrorCode` parity ガードと PR #216 PBI アーカイブ

- **ステータス**: DONE
- **台帳**: [2027-01-02-03-backlog-evidence-driven-round3.md](../2027-01-02-03-backlog-evidence-driven-round3.md)
- **RICE**: Reach 9 × Impact 2 × Confidence 1.00 / Effort 1 = **18.00**

## ユーザーストーリー

保守担当者として、Apple Intelligence のエラーコード（`src/ai/apple.rs`）・Swift ブリッジ送出コード（`src/ai/apple_bridge.swift`）・GUI 日本語案内マップ（`gui/dist/ai_metadata.js`）の乖離を CI で自動検出したい。また完了済みの PR #216 PBI 2 件を `pbi/archive/` へ整理して台帳ドリフトをなくしたい。

## 受け入れシナリオ（Gherkin）

### シナリオ 1: 3 者エラーコードの完全一致と網羅性
- **Given** `src/ai/apple.rs` の `AppleErrorCode::ALL` / `as_str`、`src/ai/apple_bridge.swift` の `code: "..."` / `availabilityError` 戻り値タプル、および `gui/dist/ai_metadata.js` の `export const FALLBACK_REASON_MESSAGES`
- **When** `node --test gui/tests/apple_error_codes_parity.test.mjs` を実行する
- **Then** Rust と JS のキー集合が 1:1 で一致し、全メッセージが空でない日本語文字列であり、Swift が送出する全コードが Rust 集合に含まれ必須 11 コードを網羅し、`formatFallbackReason` が `apple_failed` / `apple_unavailable` 両接頭辞で全 13 コードを変換する

### シナリオ 2: fail-closed 検出と負の証明
- **Given** `FALLBACK_REASON_MESSAGES` から `timeout` キーを一時削除した状態
- **When** ガードテストを実行する
- **Then** 非ゼロで失敗し、ドリフトしたキー集合を明示する

### シナリオ 3: PR #216 完了 PBI のアーカイブ
- **Given** マージ済みの PR #216 PBI 2 件（`2027-01-02-01-*`・`02-*`）
- **When** `pbi/archive/` へ移動し、台帳の相対リンクを更新する
- **Then** リンク切れなく `pbi/` 直下は台帳と `ON HOLD` 2 件のみになる

## DoD

- [x] `gui/dist/ai_metadata.js` で `FALLBACK_REASON_MESSAGES` を `export`
- [x] `gui/tests/apple_error_codes_parity.test.mjs` 追加（fail-closed 3 者検証）
- [x] 負の証明（`timeout` キー一時コメントアウトで FAILED 確認→原状復帰）
- [x] PR #216 PBI 01/02 を `pbi/archive/` へ移動し台帳 3 ファイルのリンク同期
- [x] `make ci` 通過

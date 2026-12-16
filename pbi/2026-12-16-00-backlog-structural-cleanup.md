# バックログ台帳: 大局的コードレビューと構造整理（2026-12-16）

出所: 大局的コードレビュー（2026-12-16実施、改善テーマ5件）の全候補をRICE採点しPBI化したラウンド。
過去台帳（`pbi/2026-12-09-00-backlog-structural-cleanup.md`）の継続ラウンドとして追記型で作成。

## 準備作業（フェーズ0）

- DoD反映漏れ（`pbi/2026-12-14-05-feat-ocr-measurement-anonymous-report.md`）: 実装は PR #47・GUI コミット `d67fe11` で完了、README・CHANGELOG 更新済み、`--ocr-report` の単体・E2E テストあり。未チェックだった「自動送信がない（アーキテクチャガード）」を検証してガードテストを追加し、残りの DoD を確認してアーカイブした。
- 完了済み未アーカイブ（`pbi/2026-12-15-01-feat-redact-hidden-spike.md`）: 全チェックボックス完了のためアーカイブした。調査メモ `pbi/2026-12-15-01-redact-hidden-spike-results.md` は実装 PBI から参照されるため `pbi/` に残す。
- `pbi/2026-12-15-02-feat-redact-hidden-half.md` は 2026-12-16 に利用者方針を決定済み（1A 可逆再符号化のみ、2b JPEG 境界ブロック再エンコード＋CropBox 調整を基本、3 全既知対象を含める、4 GUI も最初から共通オプションで出す）。同日 Slice 1（コア + CLI/GUI 共通オプション + Flate/CCITT G4/JPEG baseline + SMask/Mask + 共有 XObject 保持）を実装済み。Slice 2・3 は次ラウンドで技術検証・再見積もり・RICE 採点対象。
- 前回ラウンド送りの PageOverride 三重実装: `PageOverride::from_str` 共用と `cli_flags_cover_every_page_override_action` ガードで主要重複は解消済みと再評価。今回の候補から外す。

## RICE表（全候補・同一基準）

| 順位 | PBI | Reach | Impact | Conf. | Effort | RICE | 依存 |
|---|---|---|---|---|---|---|---|
| 1 | `2026-12-16-01-fix-gui-error-messages-exhaustive.md`（T3） | 5（GUI のエラー経路を月次で触る） | 1（中：英語素通し解消・規範化） | 1.0 | 1 | 5.0 | なし（先頭） |
| 2 | `2026-12-16-02-refactor-ocr-measurement-explicit-state.md`（T4） | 5（OCR 計測機能を月次で触る） | 2（大きい：プレビュー実行による報告汚染の実害解消） | 0.9 | 2 | 4.5 | なし |
| 3 | `2026-12-16-03-refactor-shared-serialize-dtos.md`（T2） | 7（検査・メタデータ項目を週次で追加） | 1（中：重複削減・契約の同期漏れ防止） | 1.0 | 2 | 3.5 | なし |
| 4 | `2026-12-16-04-refactor-cli-gui-pipeline-unification.md`（T1） | 8（CLI/GUI の実行経路をほぼ毎週触る） | 2（大きい：検証・測定のドリフト防止） | 0.8 | 4 | 3.2 | 02・03の後に（計測の明示値化とDTO整理を先に確定するため） |
| 5 | `2026-12-16-05-refactor-ocr-model-store-unification.md`（T5） | 2（モデル取得の方針変更は年数回） | 1（中：重複削減・規範化） | 1.0 | 2 | 1.0 | なし |

## 実行順（最終）

01 → 02 → 03 → 04 → 05。純RICE降順と依存順が一致し、逸脱なし。

## 依存マップとファイル所有権

- 01 / 02 / 03 / 04 は `gui/src-tauri/src/main.rs` を共有するため直列。02 → 04（パイプラインが明示的な計測値を使う）、03 → 04（DTO 整理後のスキーマで結果を返す）の順序依存。
- 05 は `src/ocr/model_store.rs` と `src/ocr/orono_model_store.rs` のみで他候補と重ならない。

## 台帳送りと再検討トリガー

- macOS署名（`pbi/2026-12-04-01-backlog-macos-codesign-notarization.md`）・Windows署名（`pbi/2026-12-04-02-backlog-windows-code-signing.md`）: `ON HOLD` 継続。再検討トリガー = オーナーの発動指示（有償契約・審査完了）。
- `pbi/2026-12-15-02-feat-redact-hidden-half.md`: 2026-12-16 に方針決定・Slice 1 実装済み（1A / 2b / 3 全対象 / 4 GUI 共通）。再検討トリガー = 次ラウンドの Slice 2（配置・ステンシル等）と Slice 3（追加形式・残留経路の技術検証・再見積もり）。
- 前回ラウンドの「PageOverride 三重実装」: 再評価の結果、規約ガードと `FromStr` 共有で解消済みのため台帳送り終了。

## 積み残しセクション

なし（レビューで出力制限による積み残しは発生しなかった）。

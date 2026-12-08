# バックログ台帳: 構造クリーンアップ（2026-12-09）

出所: 大局的コードレビュー（2026-12-09実施、テーマ4件）の全候補をRICE採点しPBI化したラウンド。
過去台帳（`pbi/2026-12-05-00-backlog.md`）の継続ラウンドとして追記型で作成。新規候補ゼロではないため空台帳にはしない。

## RICE表（全候補・同一基準）

| 順位 | PBI | Reach | Impact | Conf. | Effort | RICE | 依存 |
|---|---|---|---|---|---|---|---|
| 1 | `2026-12-09-01-refactor-output-policy-unification.md`（C1） | 9（毎回の分割実行で出力解決を通る） | 3（実害解消：上書きガードの穴） | 1.0 | 3 | 9.0 | なし（先頭） |
| 2 | `2026-12-09-02-refactor-load-analyze-pipeline.md`（C2） | 8（分割・dry-run・GUI検査の毎回） | 2（大きい：dry-run乖離の構造解消） | 1.0 | 3 | 5.3 | C1の後に（出力解決の呼び出し位置確定のため） |
| 3 | `2026-12-09-03-refactor-decision-display-tables.md`（C3） | 3（四半期に1度あるかの拡張時） | 1（中：重複削減・規範化） | 1.0 | 1 | 3.0 | C2の後に（共通関数の隣に置くため） |
| 4 | `2026-12-09-04-investigate-error-boundary-policy.md`（C4） | 6（エラー表示・macOS毎回のxattr） | 1（中：混乱削減・方針明確化） | 0.8（日本語化完成か追認かの設計判断が残る） | 2 | 2.4 | C1–C3の後に（最終形に合わせる） |

## 実行順（最終）

C1 → C2 → C3 → C4。RICE降順と依存順が一致し、純RICE順からの逸脱なし。

## 依存マップ

- C1: なし。`src/cli.rs` の出力ポリシーと `gui/src-tauri/src/main.rs` の複製をcoreへ一本化する起点。
- C2: C1に依存（出力解決の呼び出し位置が確定してから前半パイプラインを抽出）。触る範囲は `src/splitter.rs` / `src/preview.rs` でC1と重ならないが順序は守る。
- C3: C2に依存（`describe_decision` / `format_log` の移動先がC2の共通関数と隣接するため）。
- C4: C1–C3に依存（ガード・共通化の最終形に合わせて方針を固める）。

## 台帳送りと再検討トリガー

- macOS署名（`pbi/2026-12-04-01-backlog-macos-codesign-notarization.md`）・Windows署名（`pbi/2026-12-04-02-backlog-windows-code-signing.md`）: `ON HOLD` 継続。再検討トリガー = オーナーの発動指示（有償契約・審査完了）。今回のRICE採点対象外。
- DoD反映漏れ（docs-site-redesign 02）: 本ラウンド開始前の準備作業として `236cc97` で閉じ済み。新規候補と混同しない。

## 積み残しセクション

なし（レビューで出力制限による積み残しは発生しなかった）。

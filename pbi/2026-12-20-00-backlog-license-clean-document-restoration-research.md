# バックログ台帳: 権利クリーンな日本語文書復元・超解像 研究ラウンド（2026-12-20）

出所: PBI-16 の Phase 1 早期棄却ゲート結果（既存オープンウェイト候補のライセンス・学習データ権利・CPU 速度で no-go）を受け、製品実装ではなく **論文レベルの研究トラック** として設計したラウンド台帳。詳細は [研究計画書](../docs/superpowers/specs/2026-12-20-license-clean-document-restoration-research-plan.md) を参照。

関連:
- [PBI-16 Phase 1 ゲート結果メモ](2026-12-20-16-learned-document-restoration-phase1-gate-results.md)
- [PBI-17/20 の OCR 可読化結果](2026-12-20-17-ocr-document-readability-spike-results.md)
- [ぼやけた文字中心スキャン可読化ラウンド台帳](2026-12-20-00-backlog-blurry-scan-readability.md)

## 研究の目的と制約

- **目的**: 権利明確な合成日本語文書データのみを使い、軽量・CPU 実用（`tract-onnx 0.23.11`、ネイティブランタイム禁止、150 DPI 片面 2〜3 秒/頁を目安）な文書復元モデルが、PBI-15 の古典ベースラインを OCR CER/WER・字形トポロジーで改善しつつ、CJK 字形ハルシネーションと図版・色・裏写り等の保護指標を悪化させないかを検証する。結果がネガティブでも、権利クリーンなベンチマーク／ネガティブ結果論文としてまとめる。
- **研究と製品の分離**: 本ラウンドでは `src/`・`gui/`・`Cargo.toml`・製品 `tests/` を変更しない。研究コード・生成器・評価・学習設定は `research/doc-restoration/` 等の研究用ディレクトリに隔離し、製品の純 Rust・ゼロビルド GUI・無劣化既定分割・既存 OCR 契約を維持する。製品統合は研究 go 後の別 PBI とする。
- **権利・プライバシー**: 合成ページ・自前図形・OFL フォント（固定 URL / SHA-256 / ライセンス台帳）のみ。外部の過去問 PDF・抽出画像・問題文・個人情報・権利不明モデル重み・権利不明データセットを扱わない。評価ログに個人情報やファイル名を外部送信しない。
- **再現性**: データ生成 seed、train/val/test 分割、劣化ファミリ、評価指標、OCR 設定、モデル SHA-256、実行環境を記録し、第三者が同一手順を再実行できる形にする。`RUSTC_WRAPPER="" make ci` は全 PBI で緑を維持する。

## RICE 表（全候補・同一基準）

基準: `Reach = 1〜10`、`Impact = 1（中）/ 2（大）/ 3（最大）`、`Confidence = 0.0〜1.0`、`Effort = 相対工数 1〜5`。`RICE = (Reach × Impact × Confidence) / Effort`。研究トラックのため、論文・再現成果物としての波及を Reach/Impact に反映する。

| 順位 | PBI | 種別 / 状態 | SP | R | I | C | E | RICE | 依存 |
|---:|---|---|---:|---:|---:|---:|---:|---:|---|
| 1 | [2026-12-20-21-backlog-rights-clean-synthetic-document-benchmark.md](2026-12-20-21-backlog-rights-clean-synthetic-document-benchmark.md) | `backlog` / READY | 5 | 8 | 2.0 | 0.85 | 3.0 | **4.53** | なし |
| 2 | [2026-12-20-22-backlog-document-restoration-evaluation-harness.md](2026-12-20-22-backlog-document-restoration-evaluation-harness.md) | `backlog` / READY（21 後） | 5 | 8 | 2.0 | 0.80 | 3.0 | **4.27** | PBI-21 |
| 3 | [2026-12-20-23-backlog-lightweight-synthetic-restoration-prototype.md](2026-12-20-23-backlog-lightweight-synthetic-restoration-prototype.md) | `backlog` / READY（21・22 後） | 8 | 7 | 3.0 | 0.50 | 5.0 | **2.10** | PBI-21, PBI-22 |
| 4 | [2026-12-20-24-backlog-document-restoration-full-evaluation.md](2026-12-20-24-backlog-document-restoration-full-evaluation.md) | `backlog` / READY（21〜23 後） | 5 | 8 | 2.0 | 0.70 | 3.0 | **3.73** | PBI-21〜23 |
| 5 | [2026-12-20-25-backlog-document-restoration-paper-draft.md](2026-12-20-25-backlog-document-restoration-paper-draft.md) | `backlog` / READY（24 後） | 3 | 7 | 3.0 | 0.65 | 2.0 | **6.83** | PBI-24 |

## 実行順とゲート

**`PBI-21` → `PBI-22` → `PBI-23` → `PBI-24` → `PBI-25`**

- 21 と 22 は部分的に並行可能だが、22 の完全な評価には 21 の train/val/test 生成仕様とメタデータが必要。
- **PBI-23 は早期 go/no-go ゲート**: `tract-onnx 0.23.11` 互換・150 DPI CPU 速度・OCR CER/WER・字形トポロジー・ハルシネーション・保護指標の予備判定を行う。未達でも研究全体は中止せず、PBI-24/25 をベンチマーク／ネガティブ結果論文として実施する。
- **PBI-24** は test split を封印したまま事前固定指標で本評価・アブレーション・保護/人手評価・再現マニフェストを作成する。**PBI-25** は論文ドラフト・投稿先確定・内部査読・成果物公開チェックを行う。
- 各 PBI は完了時に `pbi/` 直下へ結果メモ（例: `2026-12-20-21-...-results.md`）を残し、本台帳と [pbi/2026-12-05-00-backlog.md](2026-12-05-00-backlog.md) の状態を更新する。

## ファイル所有権（予定）

- **PBI-21**: `research/doc-restoration/`（生成器・データ仕様・ライセンス台帳・テスト）、結果メモ。製品 `src/`・`gui/`・`Cargo.toml` は変更しない。
- **PBI-22**: `research/doc-restoration/`（評価指標・保護指標・ベースライン実行・レポート雛形）、結果メモ。
- **PBI-23**: `research/doc-restoration/`（学習・ONNX 変換・`tract-onnx` 検証ハーネス・設定・結果メモ）。重み・ONNX はリポジトリ外または明示ライセンス下の成果物置き場。
- **PBI-24**: `research/doc-restoration/`（本評価・アブレーション・輸出マニフェスト・集計表）、結果メモ。
- **PBI-25**: `research/doc-restoration/paper/`（論文ドラフト・図表・投稿チェックリスト）、結果メモ、必要に応じ計画書・台帳更新。

## 検証コマンド

- 文書・PBI のみの変更での既存ガード: `RUSTC_WRAPPER="" make ci`
- 研究コードのテスト: 各 PBI の結果メモに実行コマンドを記録（研究用依存は研究ディレクトリ内で管理し、製品 CI に新規依存を持ち込まない）
- 研究コードが製品の純 Rust・ゼロビルド GUI・既存契約を壊していないこと: `RUSTC_WRAPPER="" make ci` の全緑を各 PBI で確認

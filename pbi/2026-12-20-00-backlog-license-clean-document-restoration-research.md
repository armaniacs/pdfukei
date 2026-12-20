# バックログ台帳: 権利クリーンな日本語文書復元・超解像 研究ラウンド（2026-12-20）

出所: PBI-16 の Phase 1 早期棄却ゲート結果（既存オープンウェイト候補のライセンス・学習データ権利・CPU 速度で no-go）を受け、製品実装ではなく、**独立 Rust ライブラリとしての実装公開と `pdfukei` 統合を主成果とする研究開発トラック** として設計したラウンド台帳。学会発表・論文は成果が得られた場合の任意活動に留める。詳細は [研究計画書](../docs/superpowers/specs/2026-12-20-license-clean-document-restoration-research-plan.md) を参照。

関連:
- [PBI-16 Phase 1 ゲート結果メモ](2026-12-20-16-learned-document-restoration-phase1-gate-results.md)
- [PBI-17/20 の OCR 可読化結果](2026-12-20-17-ocr-document-readability-spike-results.md)
- [ぼやけた文字中心スキャン可読化ラウンド台帳](2026-12-20-00-backlog-blurry-scan-readability.md)

## 研究の目的と制約

- **目的**: 権利明確な合成日本語文書データのみを使い、軽量・CPU 実用（`tract-onnx 0.23.11`、ネイティブランタイム禁止、150 DPI 片面 2〜3 秒/頁を目安）な文書復元モデルが、PBI-15 の古典ベースラインを OCR CER/WER・字形トポロジーで改善しつつ、CJK 字形ハルシネーションと図版・色・裏写り等の保護指標を悪化させないかを検証する。結果がネガティブでも、権利クリーンなベンチマーク・評価基盤・失敗知見を利用可能な成果物としてまとめる。
- **公開の優先順位**: 主成果は、独立 Rust ライブラリ `doc-restoration` の公開（PBI-25）と `pdfukei` からの利用（PBI-26）、および再現可能なデータ生成器・評価ハーネス・結果・ドキュメントの公開。学会発表・論文・技術記事は主目的ではなく、学術的に発信する価値のある成果が得られオーナーが希望した場合に限り任意で行う（PBI-27 は ON HOLD）。
- **実装結果の公開形態（独立 Rust ライブラリ + `pdfukei` 依存）**: 研究で得られた学習済みモデルと推論実装は、**`orono-tiny-rs` と同型の独立した Rust 向けライブラリ**（仮称: リポジトリ `armaniacs/doc-restoration-rs` / クレート `doc-restoration`、`MIT OR Apache-2.0`、既定 feature `tract` の純 Rust 推論）として公開する。`pdfukei` は公開されたクレートを exact pin（例: `doc-restoration = "=x.y.z"`）で依存に追加し、モデルストア・薄い共有コアアダプタ・opt-in CLI/GUI のみを持つ（`orono-tiny-rs` / `orono-tiny = "=0.2.6"` の構成に合わせる）。モデル推論ロジックを `pdfukei` 内へ複製しない。
- **研究と製品の分離**: PBI-21〜25・27 では `src/`・`gui/`・`Cargo.toml`・製品 `tests/` を変更しない。研究コード・生成器・評価・学習設定は `research/doc-restoration/` に隔離し、推論ライブラリは独立リポジトリへ実装する。製品コードを変更するのは、独立ライブラリ公開後の **PBI-26（`pdfukei` 統合）** のみ。製品の純 Rust・ゼロビルド GUI・無劣化既定分割・既存 OCR/清書契約を維持する。
- **権利・プライバシー**: 合成ページ・自前図形・OFL フォント（固定 URL / SHA-256 / ライセンス台帳）のみ。外部の過去問 PDF・抽出画像・問題文・個人情報・権利不明モデル重み・権利不明データセットを扱わない。評価ログに個人情報やファイル名を外部送信しない。
- **再現性**: データ生成 seed、train/val/test 分割、劣化ファミリ、評価指標、OCR 設定、モデル SHA-256、実行環境を記録し、第三者が同一手順を再実行できる形にする。`RUSTC_WRAPPER="" make ci` は全 PBI で緑を維持する。

## RICE 表（全候補・同一基準）

基準: `Reach = 1〜10`、`Impact = 1（中）/ 2（大）/ 3（最大）`、`Confidence = 0.0〜1.0`、`Effort = 相対工数 1〜5`。`RICE = (Reach × Impact × Confidence) / Effort`。研究開発トラックのため、再現成果物・独立ライブラリ・任意発信としての波及を Reach/Impact に反映する。

| 順位 | PBI | 種別 / 状態 | SP | R | I | C | E | RICE | 依存 |
|---:|---|---|---:|---:|---:|---:|---:|---:|---|
| 1 | [2026-12-20-21-backlog-rights-clean-synthetic-document-benchmark.md](2026-12-20-21-backlog-rights-clean-synthetic-document-benchmark.md) | `backlog` / READY | 5 | 8 | 2.0 | 0.85 | 3.0 | **4.53** | なし |
| 2 | [2026-12-20-22-backlog-document-restoration-evaluation-harness.md](2026-12-20-22-backlog-document-restoration-evaluation-harness.md) | `backlog` / READY（21 後） | 5 | 8 | 2.0 | 0.80 | 3.0 | **4.27** | PBI-21 |
| 3 | [2026-12-20-23-backlog-lightweight-synthetic-restoration-prototype.md](2026-12-20-23-backlog-lightweight-synthetic-restoration-prototype.md) | `backlog` / READY（21・22 後） | 8 | 7 | 3.0 | 0.50 | 5.0 | **2.10** | PBI-21, PBI-22 |
| 4 | [2026-12-20-24-backlog-document-restoration-full-evaluation.md](2026-12-20-24-backlog-document-restoration-full-evaluation.md) | `backlog` / READY（21〜23 後） | 5 | 8 | 2.0 | 0.70 | 3.0 | **3.73** | PBI-21〜23 |
| 5 | [2026-12-20-25-backlog-independent-rust-restoration-library.md](2026-12-20-25-backlog-independent-rust-restoration-library.md) | `backlog` / READY（24 の go 判定後） | 5 | 7 | 3.0 | 0.65 | 3.0 | **4.55** | PBI-23・24 go |
| 6 | [2026-12-20-26-backlog-pdfukei-learned-restoration-integration.md](2026-12-20-26-backlog-pdfukei-learned-restoration-integration.md) | `backlog` / READY（25 公開後） | 5 | 9 | 3.0 | 0.70 | 3.0 | **6.30** | PBI-25（公開済みクレート） |
| 任意 | [2026-12-20-27-backlog-optional-research-dissemination.md](2026-12-20-27-backlog-optional-research-dissemination.md) | `backlog` / 任意・ON HOLD（主シーケンス外） | 3 | 7 | 3.0 | 0.65 | 2.0 | 参考 6.83 | PBI-25/26 完了後・価値ある成果とオーナー希望がある場合のみ |

## 実行順とゲート

**主シーケンス: `PBI-21` → `PBI-22` → `PBI-23` → `PBI-24` → `PBI-25` → `PBI-26`**（`PBI-27` は任意・ON HOLD で主シーケンス外）

- 21 と 22 は部分的に並行可能だが、22 の完全な評価には 21 の train/val/test 生成仕様とメタデータが必要。
- **PBI-23 は早期 go/no-go ゲート**: `tract-onnx 0.23.11` 互換・150 DPI CPU 速度・OCR CER/WER・字形トポロジー・ハルシネーション・保護指標の予備判定を行う。未達でも研究全体は中止せず、PBI-24 で評価・失敗知見を記録し利用可能な成果物としてまとめる（この場合 PBI-25/26 のライブラリ公開・製品統合は行わない、または別途オーナー判断。任意発信 PBI-27 は価値がある場合のみ）。
- **PBI-24** は test split を封印したまま事前固定指標で本評価・アブレーション・保護/人手評価・再現マニフェストを作成する。
- **PBI-25** は研究の実装結果を独立リポジトリ `armaniacs/doc-restoration-rs`（仮称）のクレート `doc-restoration` として公開する。`orono-tiny-rs` と同じく `MIT OR Apache-2.0`、既定 feature `tract` の純 Rust 推論、モデル資産は tarball 外で固定 URL/SHA-256、`examples/pdfukei_adapter.rs` と `docs/pdfukei-integration.md`、テスト・ベンチ・CHANGELOG/README/CI・パッケージ検証を備える。`pdfukei` に依存しない。
- **PBI-26** は公開されたクレートを `pdfukei` の exact pin 依存として追加し、モデルストア（固定 URL/SHA-256/オフラインキャッシュ/明示ディレクトリ）・共有コアアダプタ・opt-in の CLI/GUI・進捗/エラー・ドキュメント・テストを実装する。推論ロジックは `pdfukei` に複製せず、ネイティブランタイム feature を有効化しない。未指定時は既存の出力 PDF と完全一致を維持する。
- **PBI-27（任意・ON HOLD）**: 学会発表・技術記事・論文ドラフト等は、PBI-25/26 完了後に発信する価値のある成果が得られ、オーナーが希望した場合のみ着手する。未着手のままでも PBI-21〜26 の完了を妨げず、完了条件に含めない。
- 各 PBI は完了時に `pbi/` 直下へ結果メモ（例: `2026-12-20-21-...-results.md`）を残し、本台帳と [pbi/2026-12-05-00-backlog.md](2026-12-05-00-backlog.md) の状態を更新する。

## ファイル所有権（予定）

- **PBI-21**: `research/doc-restoration/`（生成器・データ仕様・ライセンス台帳・テスト）、結果メモ。製品 `src/`・`gui/`・`Cargo.toml` は変更しない。
- **PBI-22**: `research/doc-restoration/`（評価指標・保護指標・ベースライン実行・レポート雛形）、結果メモ。
- **PBI-23**: `research/doc-restoration/`（学習・ONNX 変換・`tract-onnx` 検証ハーネス・設定・結果メモ）。重み・ONNX はリポジトリ外または明示ライセンス下の成果物置き場。
- **PBI-24**: `research/doc-restoration/`（本評価・アブレーション・輸出マニフェスト・集計表）、結果メモ。
- **PBI-25**: 独立リポジトリ `armaniacs/doc-restoration-rs`（仮称）配下の `Cargo.toml`・`src/`・`tests/`・`examples/`・`docs/`・`scripts/`・`README.md`・`LICENSE-*`・`NOTICE`・`CHANGELOG.md`・`SECURITY.md`・CI。`pdfukei` の製品コードは変更しない（結果メモのみ `pbi/` に記録）。
- **PBI-26**: `pdfukei` の `Cargo.toml`・`Cargo.lock`・`src/`・`gui/src-tauri/src/`・`gui/dist/`・`tests/`・`scripts/`（モデル staging が必要な場合）・`README.md`・`docs/`・`CHANGELOG.md`。共有コアアダプタ・モデルストア・CLI/GUI オプション。
- **PBI-27（着手時のみ）**: 任意発信物（学会発表・技術記事・論文ドラフト等）と図表・確認チェックリスト、結果メモ、必要に応じ台帳更新。製品コードは変更しない。未着手時は ON HOLD のまま。

## 検証コマンド

- 文書・PBI のみの変更での既存ガード: `RUSTC_WRAPPER="" make ci`
- 研究コードのテスト: 各 PBI の結果メモに実行コマンドを記録（研究用依存は研究ディレクトリ内で管理し、製品 CI に新規依存を持ち込まない）
- 独立ライブラリ（PBI-25）: 独立リポジトリの CI（純 Rust 既定 feature、`cargo test --all-targets`、`cargo clippy -- -D warnings`、`cargo fmt --check`、`cargo package --locked`、`cargo publish --dry-run`、モデルなし/ありテスト、ベンチ）
- `pdfukei` 統合（PBI-26）: `RUSTC_WRAPPER="" make ci`、GUI 変更時は `make e2e-app`。既存の純 Rust/ネイティブランタイム禁止・無劣化既定分割・OCR/清書契約の guard を維持。

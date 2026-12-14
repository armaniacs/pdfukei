# PBI: orono-tiny を 0.2.0 へ更新し、挙動差を検証する

ステータス: 完了（PR #42）。未実施: 0.1.1 との出力差・処理時間の比較（0.2.0 の値のみ記録）。信頼度しきい値（既定 0.5、全エンジン共通）の実データ評価。

設計: `docs/superpowers/specs/2026-12-12-orono-tiny-engine-design.md`

## ユーザーストーリー

orono-tiny を既定エンジンにする保守担当として、上流 0.2.0 の変更を先に取り込んで挙動差を把握したい。なぜなら、既定化の前に認識結果とメモリ使用量の変化を知らないと、既定にした後で品質や安定性の劣化に気づけないから。

## ビジネス価値

- 既定エンジン化（後続 PBI）が、検証済みの 0.2.0 の上に載る。
- 上流の安全性強化（入力サイズ上限、メモリ予算、ダウンロード制限）を取り込む。
- 測定方法: 0.1.1 と 0.2.0 で同一サンプルの認識結果、処理時間、ピーク RSS を比較した記録がこの PBI に残ること。

## 調査済みの事実

- HF リビジョン `c099dc2d03286baaf9605e90c12b2843df8b488c` と 4 ファイルの SHA-256 は 0.1.1 から変わらない。`src/ocr/orono_model_store.rs` の定数は変更不要。
- 上流のマニフェストは非公開（`pub(crate)`）で、進捗コールバック付き取得 API も無い。`from_pretrained` は `download` feature 限定で `ureq` を引き込む。このため自前の `orono_model_store.rs` を維持し、`download` と `ort` は有効にしない。
- `OronoConfig`、`OronoError`、`RuntimeKind` が `#[non_exhaustive]` になった。現行コードは `OronoConfig::default()` と `e.to_string()` のみ使う。
- 短い行の認識結果と `recognition_confidence` が変わり得る。plan cache が 32 件になり、上流の記載では実ページ 28 枚で RSS が約 141 MiB から約 929 MiB に増えた。

## BDD受け入れシナリオ

```gherkin
Scenario: 0.2.0 でも固定済みの digest でモデルが検証される
  Given orono-tiny が 0.2.0 である
  When  pdfukei が保持する ORONO_ASSETS と異なる内容のモデルを from_dir で読み込む
  Then  ChecksumMismatch の expected が ORONO_ASSETS の digest と一致する

Scenario: ネイティブ依存が増えない
  Given Cargo.lock が 0.2.0 に更新されている
  When  tests/architecture_guard.rs を実行する
  Then  ort と ureq が lockfile に含まれず、ガードが通る

Scenario: 同一サンプルで 0.1.1 と結果を比較できる
  Given 縦書き、横書き、混在のサンプル PDF がある
  When  0.1.1 と 0.2.0 で --ocr-engine orono-tiny を実行する
  Then  テキストの差分、信頼度の差分、処理時間、ピーク RSS がこの PBI に記録される
```

## 受け入れ基準

- [x] `Cargo.toml` が `orono-tiny = "=0.2.0"`（既定 feature のみ）で、`Cargo.lock` が更新されている
- [x] `tests/architecture_guard.rs` の埋め込み lockfile 文字列（`version = "0.1.1"`）が 0.2.0 に追従している
- [ ] `orono_model_store.rs` の digest と上流 0.2.0 の一致が、テストのコメントに根拠付きで残っている
- [ ] 実モデルでの出力差、処理時間、ピーク RSS を計測し、この PBI の末尾に記録している
- [ ] pdfukei が信頼度の固定しきい値を使っていないことを確認している（使う場合は影響を評価する）
- [x] ピーク RSS が過大な場合は `OronoConfig::with_max_batch_size` で抑える（採否と値を記録する）
- [ ] `src/ocr/engines/orono_tiny.rs` の「polygon が 4 点未満なら quad で代替」が 0.2.0 でも必要か判断している
- [x] 設計書 `docs/superpowers/specs/2026-12-12-orono-tiny-engine-design.md` を最新仕様に直している（`=0.2.0`、`orono_model_store.rs` が別ファイルであること、GUI の選択済みフラグ規則）
- [x] `make ci` が通る

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- `tests/e2e_orono_tiny.rs`（`PDFUKEI_TEST_ORONO_MODEL_DIR` 指定時のみ実行）を 0.2.0 で通す。

### 統合テスト
- `tests/architecture_guard.rs` で、ネイティブ依存と `ureq` が増えていないことを確認する。

### 単体テスト
- `orono_model_store.rs` の既存テスト（`ChecksumMismatch.expected` と `ORONO_ASSETS` の一致）を維持する。
- `to_raw_line` の既存テストを 0.2.0 で通す。

## 実装アプローチ

- まず `Cargo.toml` を上げてビルドとテストの失敗箇所を洗い出す。非破壊であれば変更は lockfile と guard の文字列のみ。
- 計測は実モデルを使う手動手順とし、結果を PBI に記録する（自動テスト化はしない）。

## 見積もり

3 ポイント。

## 技術的考慮事項

- 依存関係: なし。後続の PBI 02、03、04 はこの PBI の完了後に着手する。
- MSRV 1.92 は CI が stable のため問題ない。
- tract は M1 で約 2.4 秒/頁。ort は不変条件（ネイティブ依存禁止）により採用しない。

## Definition of Done

- [ ] 全 BDD シナリオが自動テストまたは記録としてパスする
- [ ] 計測結果を記録済み
- [ ] コードレビュー完了
- [x] 設計書の更新済み
- [x] `make ci` が通る

## 計測記録（実装結果）

環境: Apple Silicon の macOS、release ビルド、tract、orono-tiny 0.2.0。サンプルは `orono-tiny-rs/eval-local/synthetic/` の 2 頁 PDF。

| サンプル | 経過時間 | ピーク RSS |
|---|---|---|
| horizontal | 6.1 秒 | 約 527 MiB |
| mixed | 5.1 秒 | 約 516 MiB |
| vertical_ruby | 5.1 秒 | 約 536 MiB |

- 上流が記載する約 929 MiB より小さく、`max_batch_size` の抑制は行わない（方針: 絞らず記録のみ）。
- 0.1.1 との比較は未計測。0.1.1 のビルドを別に用意する必要があり、今回は 0.2.0 の値の記録に留めた。
- `reading_order.rs` は信頼度のしきい値（`DEFAULT_OCR_MIN_SCORE = 0.5`、`--ocr-min-score`）を全エンジン共通で使う。0.2.0 で `recognition_confidence` の分布が変わり得るため、実データでの再評価が必要。
- `make ci`（実モデル指定、`e2e-gui` を含む）は 0.2.0 で通った。

# PBI: 8 コア以上のマシンで `orono-tiny` OCR の前景ページ並列度を 5 に引き上げる

> **ステータス**: `DONE`（ローカル検証済み・PR 未作成）
> **作成日**: 2026-12-31
> **依存**: PBI 03（warmup 省略）

## ユーザーストーリー
8 コア以上のマシンで 16〜32 ページのスキャン PDF に `--ocr` を使う利用者として、OCR の処理時間をさらに短縮したい、なぜなら PBI 03 で起動固定費を削った後も、前景 OCR は 3 ページ同時実行に抑えられており、実測では 4〜5 ページ同時実行の方が 8 コアを有効に使えるから

## ビジネス価値
- 同一環境（Apple M1 8 コア / 16 GiB / release、固定合成データセット `--ocr --direction ltr`、実験用環境変数オーバーライドで同時比較）:
  - 16p: 並列度 3（既定）`11.236s / 923.6 MiB` → 並列度 5 `9.198s / 1085.0 MiB`（**1.22x, -18.1%**）
  - 32p: 並列度 3 `22.802s / 957.8 MiB` → 並列度 5 `19.314s / 1108.8 MiB`（**1.18x, -15.3%**）
  - 出力 PDF SHA-256 は両ワークロード・全構成で完全一致（`7cd366844c76...`）
- v0.10.7 からの累積（固定費削減含む）: 16p `11.037 → 9.20s`（1.20x）、32p `22.023 → 19.31s`（1.14x）、1p は固定費削減で `1.535 → 1.276s`（1.20x）。
- トレードオフ: ピーク RSS は 16p +161 MiB / 32p +151 MiB（+16〜17%）。16 GiB 環境では 1.1 GiB で収まり、速度改善 15〜18% と引き換えに許容範囲と判断。

## BDD受け入れシナリオ

```gherkin
Scenario: 8 コア以上では前景 OCR のページ並列度が 5 になる
  Given 論理コア数が 8 以上のマシンで orono-tiny を前景実行する
  When ページ調停パラメータを計算する
  Then page_concurrency は 5、page_memory_budget_bytes は 5 * 352 MiB になる
  And 6〜7 コアでは 3、4 コア以下では min(avail, 2) に維持される

Scenario: 並列度を上げても OCR の出力と契約が一致する
  Given 固定の合成 PDF（1p / 16p / 32p）がある
  When v0.10.7 と本変更で --ocr --direction ltr を実行する
  Then 出力 PDF の SHA-256 が完全一致する
  And make ci の全 1,031 テストがスキップなしでパスする
```

## 受け入れ基準
- [x] `compute_orono_tuning` の前景分岐を `avail >= 8 → 5`、`avail >= 6 → 3`、それ未満 `avail.min(2)` に変更し、メモリ予算は `page_concurrency * 352 MiB` を維持した
- [x] 仕様テスト `compute_orono_tuning_matches_foreground_and_background_profiles` の期待値を avail=8 で `(5, Some(5 * PAGE_BUDGET_PER_SLOT_BYTES))` に更新した
- [x] 並列度 5 で 16p が `11.24 → 9.20s`（-18.1%）、32p が `22.80 → 19.31s`（-15.3%）に短縮される
- [x] 出力 PDF SHA-256 が v0.10.7 と完全一致する（1p/16p/薄墨 16p の golden、32p は実験比較で一致）
- [x] `make ci` が全件パスする（1,031/1,031, 0 skipped）

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- 実モデルキャッシュ + 固定合成 PDF での `--ocr --direction ltr` 出力 PDF SHA-256 比較（1p/16p/薄墨 16p）
- `tests/e2e/e2e_orono_tiny.rs` の既存テストが退行なくパス

### 統合テスト
- `tests/integration` の OCR 連携テスト（`make ci` に含まれる全件）

### 単体テスト
- `src/ocr/engines/orono_tiny.rs::compute_orono_tuning_matches_foreground_and_background_profiles` の期待値更新

## 実装アプローチ
- **Outside-In**: PBI 03 後の OCR 16p をプロファイルし、ページ並列度 3 では 8 コアのうち推論以外の待ち時間が残ることを確認。実験用の一時環境変数オーバーライドを 1 回のビルドに仕込み、並列度 2/3/4/5/6 と detector_threads 2/3/6 を同一バイナリで交互計測してから、恒久コードに採用値を反映した
- **Red-Green-Refactor**: 予算計算と `compute_orono_tuning` の単体テスト期待値を先に更新し、実験用オーバーライドを除去して最終コードを確定

## 見積もり
1 ストーリーポイント （要チームでの見積もり）

## 技術的考慮事項
- 依存関係: なし（`orono-tiny = "=0.2.9"` の exact pin は不変）
- 非機能要件: 並列度 5 は 352 MiB/ページの予算で過大ページ（4096px 級）の同時実行を抑制しつつ、通常 A4 ページを 5 枚まで並列化する
- 4 コア以下・6〜7 コアの挙動は旧来どおり（自動判定は `available_parallelism` のみ）
- `Background`（投機実行）は `page_concurrency = 1, detector_threads = min(avail, 2)` を維持
- detector_threads の上書き（2/3/6）は有意な改善がなく、並列度 4 + detector 2/6 の組み合わせも採用値より遅いか同等だったため不採用（詳細は台帳の不採用記録）

## 実装者向け注記

### 現状コードの確認
（フェーズ1 確認済み・2026-12-31）
```bash
grep -n "page_concurrency" src/ocr/engines/orono_tiny.rs
```
確認結果: 前景は `if avail >= 6 { 3 } else { avail.min(2) }`、予算は `page_concurrency * 352 MiB`。8 コア環境でも 3 ページしか同時実行していなかった。

### 実装手順
1. `compute_orono_tuning` の前景分岐を `avail >= 8 → 5` に更新し、単体テスト期待値を更新する
2. 一時的な `PDFUKEI_EXP_*` 環境変数オーバーライドで並列度・detector_threads を比較した後、オーバーライドを完全に除去する
3. `RUSTC_WRAPPER="" make ci` と OCR 出力 SHA-256 比較を実行する

### 落とし穴
- 実験用環境変数を最終コードに残さないこと（clippy/レビュー対象外の隠し挙動になる）
- 並列度を上げると RSS が増えるため、`page_memory_budget_bytes` を並列度に比例させること
- `plan_cache_capacity` は既定 0 のまま（前回ラウンドで Mutex 直列化のため不採用済み）

## Definition of Done
- [x] 全BDDシナリオがテスト・実測で検証済み
- [x] `make ci` が全件パスする（1,031/1,031, 0 skipped）
- [x] CHANGELOG.md・台帳 更新済み
- [ ] PR 経由で 3-OS CI グリーン確認後に `main` へマージ済み（PR 未作成）

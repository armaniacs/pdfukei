# PBI: Python/シェル/スクリーンショットスクリプトの重複処理を整理する

> ステータス: **DONE**（2026-12-28 起票・挙動不変リファクタリング完了）

## ユーザーストーリー
リリース・ドキュメント整備担当として、Python スクリプト間の `sha256_file` 重複、`stage-ocr-models.py` の手書き引数解析と usage 二重記述、シェル 2 本の version 抽出 awk 重複、`capture-doc-screenshots.mjs` の canvas 生成コピーを整理したい、なぜなら検証やバージョン取得の実装が散在し、変更時の不整合がリリース作業を壊すから

## ビジネス価値
- ハッシュ検証・バージョン取得・スクリーンショット生成の定型を 1 実装にし、リリース/ドキュメント生成の再現性を高める
- CLI 引数仕様・usage・出力ファイル・スクリーンショット内容は完全に不変（測定方法: Python unittest・`py_compile`・`bash -n`・既存スクリプト実行結果の一致）

## 優先度
- 順位: 9 / 12（ラウンド台帳: [2026-12-28-00-backlog-code-simplification.md](../2026-12-28-00-backlog-code-simplification.md)）
- RICE スコア: **1.90**（Reach=4 / Impact=1 / Confidence=0.95 / Effort=2.0 SP）
- 依存関係: なし（Batch 2）

## BDD受け入れシナリオ

```gherkin
Scenario: モデルステージングとベンチマークが同じハッシュ計算を使う
  Given 複数チャンクからなるファイルがある
  When 両スクリプトのハッシュ検証を実行する
  Then 計算結果は従来の SHA-256 と一致し、既存ファイルのスキップ判定も同じである

Scenario: stage-ocr-models.py の引数解析と usage が従来の契約を保つ
  Given 宛先・--manifest・--retries・-h/--help・未知引数が渡される
  When スクリプトを実行する
  Then 受け付ける引数、既定値、usage 文言、終了コードは変更前と一致する

Scenario: ビルド/e2e スクリプトのバージョン抽出とスクリーンショット生成が同一結果を出す
  Given Cargo.toml の [package].version と合成ページ用の描画パラメータがある
  When シェル 2 本とスクリーンショットスクリプトを実行する
  Then 抽出バージョンは同じ値になり、生成画像の寸法・描画・出力名は変更前と一致する
```

## 受け入れ基準
- [x] `scripts/benchmark-ocr-release.py:34-39` と `scripts/stage-ocr-models.py:23-28` の同一 `sha256_file` を共通モジュール（例: `scripts/_hash.py`）または既存共有手段へ抽出し、両スクリプトから利用する
- [x] `scripts/stage-ocr-models.py:53-72` の手書き引数解析と usage 二重記述（`11` 行目と `55` 行目）を `argparse` に揃え、受け付ける引数・既定値・help/usage の意味・エラー時終了コードを維持する（既存のテスト契約があれば文言は合わせる）
- [x] `scripts/build-macos-app.sh:7-16` と `scripts/e2e-gui.sh:25-34` の version 抽出 awk 重複を共有シェル関数/スクリプトへ抽出するか、`build-macos-app.sh:37-38` の `cargo metadata` 経路を再利用する形で単一化する
- [x] `scripts/capture-doc-screenshots.mjs:343-354`, `388-408` を中心とする `makeSynthetic*` 関数群の 1600×1128 キャンバス生成・白塗り・中央クリースの linearGradient・ページ番号描画のほぼコピーを `createSpreadCanvas()` / `drawPageNumber()` 等のヘルパへ寄せる（グラデーション幅など差分は引数化）
- [x] スクリプトの外部インターフェース（引数・環境変数・出力ファイル名・標準出力/エラー文言）を変更しない
- [x] `python3 -m py_compile`、`python3 -m unittest discover -s scripts/tests`、`bash -n`、`make ci` が全緑である（該当する場合 `node --check` も）

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- `make check` に含まれる `py_compile`・Python unittest・`bash -n`・JSON 検査を通す
- 可能なら `scripts/capture-doc-screenshots.mjs` の合成ページ生成を既存の実行手順で再実行し、生成物の寸法/内容が一致することを確認する（外部依存がある場合は実行可能な範囲で）

### 統合テスト
- `scripts/tests` の既存 Python テストを変更なしで全緑にする
- `scripts/build-macos-app.sh` のバージョン抽出部分を `bash -n` と抽出値の一致で確認する

### 単体テスト
- 共有 `sha256_file` の既知ベクタ（空・1MiB 超・複数チャンク）
- `stage-ocr-models.py` の引数解析（既定値・`--manifest`・`--retries`・help・未知引数）
- バージョン抽出関数が `[package]` 外の `version` を無視し `[package].version` を返すこと
- スクリーンショットヘルパの canvas 寸法・グラデーション位置・ページ番号描画引数の等価（Node テスト可能なら追加）

## 実装アプローチ
- **Outside-In**: `make check` のスクリプト検査をベースライン green にし、抽出する関数のテストを先に追加（可能な範囲）
- **Red-Green-Refactor**: Python 共有 → argparse → シェル version → JS canvas の順に小分けに実施
- 縦スライス順:
  1. ベースライン確認（`make check`）
  2. `sha256_file` 共通化と `stage-ocr-models.py` の argparse 化
  3. シェル version 抽出の共通化
  4. `capture-doc-screenshots.mjs` の canvas/page number ヘルパ化
  5. `RUSTC_WRAPPER="" make ci`

## 見積もり
2 SP（要チームでの見積もり）

## 技術的考慮事項
- 依存関係: なし
- テスタビリティ: Python 標準ライブラリのみ、Node は既存の依存なし環境を維持
- 非機能要件: スクリプトはオフライン・再現可能であること。新規外部依存を加えない

## 実装者向け注記

### 現状コードの確認（フェーズ0実施済み 2026-12-28）
実行した確認:
```bash
rg -n "def sha256_file" scripts/*.py
sed -n '1,90p' scripts/stage-ocr-models.py
rg -n "in_pkg|\[package\]" scripts/build-macos-app.sh scripts/e2e-gui.sh
rg -n "makeSynthetic|linearGradient|createElement\(\"canvas\"\)" scripts/capture-doc-screenshots.mjs
```
確認結果:
- `sha256_file` が `benchmark-ocr-release.py:34-39` と `stage-ocr-models.py:23-28` に同一実装で存在
- `stage-ocr-models.py` は手書きの引数解析で usage を 2 箇所に記述
- シェル 2 本に同じ awk ヒアドキュメントが存在
- `capture-doc-screenshots.mjs` の複数 `makeSynthetic*` 関数で canvas 生成・グラデーション描画がほぼコピー

### 実装手順
1. `RUSTC_WRAPPER="" make check` でベースライン確認
2. `scripts/_hash.py`（または同等）に `sha256_file` を抽出し、両スクリプトの import 経路を調整（`sys.path` 注意）
3. `stage-ocr-models.py` を `argparse` 化（usage/help 文言は従来の意味を維持）
4. シェルの version 抽出を共有化し、両スクリプト実行で一致確認
5. `capture-doc-screenshots.mjs` の canvas/page number 共通ヘルパ化
6. `RUSTC_WRAPPER="" make ci`

### 落とし穴
- `stage-ocr-models.py` は単体実行される。相対 import にすると `python3 scripts/stage-ocr-models.py` が失敗するため、スクリプトディレクトリを `sys.path` に含める等の実行経路を確認する
- `e2e-gui.sh` は `set -euo pipefail` 下。共有シェルの `source` パスを `ROOT_DIR` 基準で正しく解決する
- `capture-doc-screenshots.mjs` の出力画像はドキュメント用スクリーンショット。ピクセル差が出ないよう描画順・フォント・座標を維持する
- Python テストの有無と CI 実行範囲（`Makefile` の `check`）を確認し、新規ファイルがテスト対象外にならないようにする

## Definition of Done
- [x] 全 BDD シナリオが自動テストとして実装されパスする
- [x] 受け入れ基準をすべて満たす
- [x] `RUSTC_WRAPPER="" make ci` が全緑
- [ ] コードレビュー完了
- [x] リファクタリング完了（グリーン後）
- [ ] 完了後 `pbi/archive/` へアーカイブし、台帳の RICE 表を更新する

## 実装結果メモ（2026-12-28）

### 変更ファイル
- `scripts/_hash.py`（新規）: 共通 `sha256_file()`。1 MiB チャンク読み取りで従来実装と同一の SHA-256 を返す。
- `scripts/benchmark-ocr-release.py`: `sha256_file` を `_hash` から import（`scripts/` を `sys.path` に追加）。
- `scripts/stage-ocr-models.py`: `sha256_file` を `_hash` から import。手書きの引数解析と usage 二重記述を `argparse`（`build_parser()`）に統一。`-h/--help`・引数なし時は従来どおり usage 1 行を stdout に出し終了コード 0/2、未知引数は `unknown argument: ...` を stderr に出して終了コード 2、既定 `--retries=3`・既定マニフェスト `ocr-models-orono-tiny.json` を維持。
- `scripts/_cargo-version.sh`（新規）: `cargo_package_version()` シェル関数に version 抽出 awk を集約。
- `scripts/build-macos-app.sh`, `scripts/e2e-gui.sh`: `_cargo-version.sh` を `ROOT_DIR` 基準で source し、重複 awk を削除。
- `scripts/capture-doc-screenshots.mjs`: スタブ内に `createSpreadCanvas()`（1600×1128 白塗り＋任意の中央クリース linearGradient）と `drawPageNumber()` を追加し、spread/cover/answer の canvas 生成とページ番号描画を共通化。クリーズ位置・幅・濃さは引数化（spread: x=772/w=56/alpha=0.04、cover: x=775/w=50/alpha=0.035）。描画順・座標・フォントは不変。テスト用に `buildTauriStubScript` を export し、直接実行時のみ `main()` を起動するガードを追加。
- `scripts/tests/test_scripts_helpers.py`（新規）: 共有ハッシュ（空・abc・1 MiB 超・複数チャンク）、両スクリプトの共有利用、`stage-ocr-models.py` の parser 既定値・`--manifest`/`--retries`・help/usage・未知引数終了コード、シェル版抽出（`[package]` 外の version を無視）、スクリーンショットスタブの canvas 寸法/グラデーション/ページ番号描画の Node 単体テストを追加。

### 検証結果
- `python3 -m py_compile scripts/benchmark-ocr-release.py scripts/stage-ocr-models.py scripts/_hash.py scripts/tests/test_scripts_helpers.py`: 成功
- `bash -n scripts/build-macos-app.sh scripts/e2e-gui.sh scripts/_cargo-version.sh`: 成功
- `node --check scripts/capture-doc-screenshots.mjs`: 成功
- `python3 -m unittest discover -s scripts/tests -p 'test_*.py'`: 35 tests OK（既存テスト含む）
- `RUSTC_WRAPPER="" CARGO_TARGET_DIR=/Users/yaar/Playground/pdfukei/target make ci`: 全緑（check: 265 GUI JS tests pass / Python 35 tests OK / bash -n / py_compile 成功、test: Nextest 822 tests all pass）

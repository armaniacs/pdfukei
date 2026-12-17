# PBI: `--redact-hidden` の画像寸法・演算を検査し、悪意ある PDF での panic / OOM を防ぐ

ステータス: DONE

優先度: 順位7 / RICE 5.4（Reach 4 × Impact 3 × Conf 0.9 / Effort 2）
依存: なし（他と並列可）

## ユーザーストーリー

`--redact-hidden` を使う利用者として、壊れた・悪意ある PDF を渡してもアプリが panic したりメモリを確保しすぎたりせず、理由つきのエラーで終わるようにしたい、なぜなら画像辞書の `Width` / `Height` は信頼できない入力で、未チェックの乗算や巨大な確保に使われているから。

## ビジネス価値

- 不正な PDF によるプロセスクラッシュ・OOM（DoS）を防ぎ、失敗時は `PdfukeiError::Redact` として扱える。
- 画像形式ごとの境界処理が `checked_mul` と上限で一貫し、保守担当が安全性を追いやすくなる。
- 測定方法: 極端な寸法・非有限値のテスト PDF が panic せずエラーになること。

## BDD受け入れシナリオ

```gherkin
Scenario: 巨大または非有限の画像寸法を拒否する
  Given PDF の画像辞書に非常に大きい Width / Height または無限大の Real が入っている
  When  --redact-hidden を付けて分割する
  Then  アプリは panic や過大なメモリ確保をせず、理由つきのエラーを返す

Scenario: 画像サイズの乗算がオーバーフローする境界でも安全に失敗する
  Given Width × コンポーネント数 × ビット深度 が usize を超える画像辞書がある
  When  redact 処理が画像データの必要長を計算する
  Then  オーバーフローを検出してエラーを返す（デバッグビルドでは panic しない）

Scenario: 通常サイズの画像は従来どおり redact できる
  Given 通常の Flate / JPEG / CCITT G4 画像を含む PDF がある
  When  --redact-hidden で分割する
  Then  既存の redact テストと同じ出力が得られる
```

## 受け入れ基準

- [x] `dict_usize` が負の値・非有限の Real・過大な整数を拒否し、上限付きの値だけを返す（例: 辺と画素数の上限）
- [x] 画像サイズ・行バイト数・必要バイト数の計算を `checked_mul` / `checked_add` にし、オーバーフロー時は `PdfukeiError::Redact` を返す
- [x] CCITT G4 処理が `Vec::with_capacity(height)` と `fax` 呼び出し前に寸法上限を検査する
- [x] 既存の redaction テスト（`tests/redact_hidden.rs` 等）がすべて通る
- [x] 巨大寸法・オーバーフロー・非有限値の回帰テストを追加する
- [x] `make ci` が通る

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- 巨大寸法の画像辞書を持つ合成 PDF を CLI で `--redact-hidden` 実行し、panic せずエラー終了することを確認する（プロセス終了コードと stderr）。

### 統合テスト
- `tests/redact_hidden.rs` に既存形式の回帰テストを維持しつつ、異常寸法の PDF で `Result::Err` を確認する。

### 単体テスト
- `dict_usize` の境界値（0、負、非有限、上限ちょうど、上限 + 1）。
- `row_bytes` と必要長計算のオーバーフロー境界。
- CCITT の巨大 `Height` / `Width` で確保前にエラーになること。

## 実装アプローチ

- Outside-In: 極端な寸法の PDF を redact して panic/エラーにならないことを確かめるテストを先に書き、Red を確認する。
- Red-Green-Refactor: 寸法上限の定数と検証ヘルパーを `redact::raster` に追加し、`ccitt.rs` と `jpeg.rs` の寸法取得も同じ経路にする。

## 見積もり

2 SP

## 技術的考慮事項

- 依存関係: なし。
- 上限の目安: ページの表示寸法・`MAX_OCR_RENDER_DIM_PX` 等の既存上限を参考に、メモリ使用量が現実的になる値（例: 1 辺 100,000 px 未満、総画素数 1 億未満など）を設定し、既存の実画像テストを壊さないことを確認する。
- `Object::Real` は NaN / Infinity を取り得る。`is_finite()` と整数性を確認する。
- `--redact-hidden` は Slice 2/3 で拡張中だが、今回の変更は画像寸法の安全境界のみに限定する。

## 実装者向け注記

### 現状コードの確認

```bash
rg -n "dict_usize|row_bytes|for .* in 0\.\.|with_capacity|as usize" src/redact/
sed -n '250,310p' src/redact/raster.rs
sed -n '420,520p' src/redact/raster.rs
sed -n '1,90p' src/redact/ccitt.rs
```

確認時点の実装:
- `src/redact/raster.rs:257-266` の `dict_usize` は `Integer(i) if *i > 0` なら `*i as usize`、`Real(f) if *f > 0.0` なら `*f as usize` を返す（無限大で飽和）。
- `src/redact/raster.rs:423-425` の `row_bytes` は `(width * spec.components * spec.bpc as usize).div_ceil(8)` と未チェック乗算。
- `src/redact/raster.rs:457-468` は `raw.len() < old_rb * spec.height` と未チェック乗算の後にスライスする。
- `src/redact/ccitt.rs:16-24, 69` は `width` / `height` を上限なしで取得し `Vec::with_capacity(height)` を確保する。

### 実装手順

1. `src/redact/raster.rs` のテスト（または `tests/redact_hidden.rs`）に異常寸法のケースを追加する。
2. `dict_usize` を有限性・整数性・上限付きへ変更し、呼び出し側で寸法上限を適用する。`width * height` など複数項目の積も `checked_mul` で検証する。
3. `row_bytes` を `Result<usize>` にするか、呼び出し前に寸法上限で保証したうえで `checked_mul` を使う。`rewrite_generic_samples` の長さ計算・`vec![0u8; new_rb * new_h]` も安全な値に置き換える。
4. `ccitt.rs` で `fax::decoder::decode_g4` 前に上限・`width * height` の妥当性を確認する。
5. `jpeg.rs` の `pdf_w` / `pdf_h` も同じ検証を通ることを確認する。
6. `cargo test --test redact_hidden`、`make ci` を実行する。

### 落とし穴

- 上限を小さくしすぎると既存のフィクスチャ（`tests/fixtures/redact_gray.jpg` 等）や通常のスキャン画像を壊す。既存テストの画像寸法を確認してから定める。
- `usize` は 64-bit と 32-bit で範囲が違う。32-bit 環境でオーバーフローしないよう、上限定数を `usize` の範囲外にならない形で定義する。
- エラーメッセージにはページ番号・画像のコンテキストを付ける既存方針を維持する。
- `redact` 配下は最近サブモジュール分割された（PBI 18）。`raster.rs` / `ccitt.rs` の可視性（`pub(super)`）を保つ。

## Definition of Done

- [x] 全 BDD シナリオが自動テストとして実装されパスする
- [x] テストカバレッジが基準を満たす（E2E/統合/単体すべて）
- [x] `make ci` が通る
- [x] コードレビュー完了
- [x] リファクタリング完了
- [x] ドキュメント更新済み（必要な場合: ユーザー向け挙動・CLI 仕様の変更なし）

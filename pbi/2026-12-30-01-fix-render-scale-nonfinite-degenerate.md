# PBI: `render_scale_for` の非有限・縮退入力硬化（巨大 `/MediaBox` overflow の abort 貫通閉鎖）

> **ステータス**: **DONE**（2026-12-30 実装・検証完了）
> **ラウンド**: PR #193 レビュー修正ラウンド（2026-12-30）― 台帳: [2026-12-30-00-backlog-pr193-review-fixes.md](2026-12-30-00-backlog-pr193-review-fixes.md)

## ユーザーストーリー
pdfukei の利用者として、壊れた／悪意ある `/MediaBox` を持つ PDF を開いてもアプリが abort でプロセスごと落ちてほしくない、なぜなら 40 桁整数の MediaBox は hayro で `f32::INFINITY` になり、`render_scale_for` の非有限分支が `base_scale` を返し、hayro が 65535×65535 px（約 17.2 GB）を割り当てて `vec!` 失敗で abort する（`catch_unwind` の panic 包囲を貫通する）から。

## 優先度
- 台帳: PBI 01（RICE 9.0: R3 I3 C1.0 E1 / 出所: PR #193 レビュー Critical #1 + Suggestion 2）
- 依存関係: なし（先行 PBI なし）。PBI 03 が本 PBI と同じ rendering ファイル群の doc・境界テストを触るため、03 は本 PBI 完了後に実施する
- 分類: fix（新失敗モード: 非有限・不正ジオメトリのページは abort せずエラーまたは上限内寸法で返る。正常系不変）

## 背景（PR #193 レビュー確定事項・2026-12-30 実測）

- `src/render_session.rs:108-116` `render_scale_for` は `!max_side_pt.is_finite() || max_side_pt <= 0.0` のとき `base_scale` をそのまま返す
- 到達経路（`hayro-syntax-0.10.0` / `hayro-0.10.0` / `vello_cpu-0.4.0` のソースで確認）:
  - `/MediaBox` の 40 桁整数は `hayro-syntax-0.10.0/src/object/number.rs:270-275` の `number.parse::<f64>()` で f64 として読まれ、`Rect::from_arr`（`rect.rs:57-70`）が `f32` へ変換して `inf` になる
  - `Page::base_dimensions`（`page.rs:304-316`）は nearly-zero 判定のみで有限性を見ないため `render_dimensions()` は `(inf, inf)` を返す
  - `hayro-0.10.0/src/lib.rs:273-276` の `(width * x_scale) as u16` は Rust の飽和キャストで 65535 になり、`vello_cpu::RenderContext::new(65535, 65535)` が約 17.2 GB の `vec!` 確保に失敗して abort（`catch_panic` / `catch_unwind` では捕まえられない）
- 4 経路すべてが該当: `src/preview/render.rs:767`（inf 幅 → base_scale は `(target_w / inf).clamp(0.4, 2.0)` = 0.4）・`src/clean/orientation.rs:249`（固定 1.0）・`src/ocr/render.rs:28`（DPI base）・`src/clean/compose.rs:491`（`analysis_render_scale`・base 2.083）。旧 `analysis_render_scale` 由来の分支を PBI 2026-12-29-08 が 3 経路へ広げた結果、同 PBI が塞ぐと主張した「巨大 MediaBox による abort 貫通」が非有限入力でそのまま可能
- 縮退入力の doc 契約矛盾（Suggestion 2）: `src/render_session.rs:91-94,99-100` の doc は「floored at at least 1 px」「can never push the long side past `max_px`」「Normal pages keep `base_scale` bit-identically」と書くが、実装は (a) `base_scale <= 0` をそのまま返す、(b) `base_scale = NaN` は `f64::min` の NaN 無視により `max_px / max_side_pt` に化ける、(c) `max_px < 1.0` では floor が cap を超える、(d) preview は inf 幅で `base_scale = 0.4` になるため `render_scale_for` 単体の修正だけでは防げない
- 既存テスト（`src/render_session.rs:236` の `render_scale_for_caps_long_side_and_keeps_normal_pages_bit_identical`・`src/clean/compose.rs:818-848`）は `huge_pt * scale` の f32 積のみで、実 `/MediaBox` → Pixmap 寸法を検証していない

## ビジネス価値
- 非有限 `/MediaBox` の PDF を preview・方向判定・OCR・解析の 4 経路のいずれで処理してもプロセスが abort しない（測定方法: 40 桁 MediaBox fixture の回帰テストで「abort せずエラーまたは上限 px 以内」を assert）
- `render_scale_for` が全入力ドメイン（inf / NaN / 0 / 負 / `max_px < 1`）で doc 契約を満たし、将来の呼び出し元が安全でない値を受け取らない（測定方法: 縮退入力テーブルの単体テスト）

## BDD受け入れシナリオ

```gherkin
Scenario: 非有限 MediaBox のページが abort せず拒否または上限内で描画される
  Given 40 桁整数の MediaBox を持つ PDF がある
  When プレビュー・方向判定・OCR・解析のいずれかの経路でページを描画する
  Then プロセスは abort せず、エラーまたは長辺上限 px 以内の Pixmap で返る

Scenario: 縮退入力でも render_scale_for の契約が成り立つ
  Given max_side_pt が inf / NaN / 0 / 負、または base_scale が 0 / 負 / NaN、または max_px が 1 未満である
  When render_scale_for を呼ぶ
  Then 非有限 max_side_pt で base_scale をそのまま返さず、doc の契約（有限・正・上限内）と一致する値が返るか、入口検証で明示的に拒否される

Scenario: 正常ページのスケールは不変
  Given 長辺が各経路の上限 px 以内の通常ページがある
  When 4 経路で描画する
  Then スケールは現行とビット単位で同一である
```

## 受け入れ基準
- [x] 非有限・非正のページ寸法（`render_dimensions()` が inf / NaN / 0 / 負）を描画前に検出し、abort を起こさず `PdfukeiError::VisualRender` 系エラー（または上限内寸法）で返す。検証は共有ヘルパ 1 箇所に置き、4 経路すべてが通る → 共有入口 `render_page_scaled` を `Result<Pixmap>` 化し、入口で `page.render_dimensions()` の有限性・正値、`scale` の有限性・正値、scaled dims の有限性と `MAX_PIXMAP_SIDE_PX`（8192.0）上限を検証して `PdfukeiError::VisualRender` で拒否。preview・orientation・OCR・compose の 4 経路が `?` で伝播（orientation は `.ok()?` で投票スキップ）。独自描画の `src/detector/analyze.rs:292-297`（VisualRenderContext）にも非有限・非正の寸法検査を追加
- [x] `render_scale_for` の doc 契約と縮退入力の挙動を一致させ、単体テストで固定（max_side_pt inf/NaN/0/負・base_scale 0/負/NaN・max_px < 1） → 非有限・非正の `max_side_pt`/`base_scale`/`max_px` で `0.0` を返し、`max_px < 1.0` では 1px floor を適用しない実装へ変更（旧: 非有限 `max_side_pt` で `base_scale` 返却）。doc も新契約に更新。`render_scale_for_degenerate_inputs_never_leak_an_uncapped_scale`（13 ケースの縮退入力）で固定
- [x] 40 桁整数 `/MediaBox` の回帰テストを追加（合成 PDF を preview の公開経路へ通し、abort せずエラーまたは上限内で完了することを assert） → `render_page_scaled_rejects_non_finite_media_box_geometry` を追加: `Object::Real(1e40)` で合成した PDF で `render_dimensions()` が `(inf, inf)` になることと `render_page_scaled` が `VisualRender` エラーを返すことを assert（公開 preview 経路ではなく全 4 経路が通る共有入口 `render_page_scaled` レベルで検証）
- [x] 正常ページ（長辺が各 cap 内）のスケール・出力バイトは現行と同一（既存 parity pin 無変更で通過） → 既存 `render_scale_for_caps_long_side_and_keeps_normal_pages_bit_identical` の正常ページ parity assert は無変更で通過。同テストの旧縮退 2 assert（0→base・NaN→base）のみ新契約へ更新
- [x] 新失敗モードは非有限・不正ジオメトリのページのみ（エラー文言は既存 `VisualRender` 形式を踏襲）。CLI/JSON 契約・正常系出力・IPC 名は不変 → 新失敗モードは非有限・非正ジオメトリ／縮退 scale のページのみで `PdfukeiError::VisualRender` を返す。正常ページの scale・出力は既存 parity pin 無変更で不変。CLI/JSON 契約・IPC 名は未変更
- [x] 既存テストの削減・緩和なし・`RUSTC_WRAPPER="" make ci` 全緑 → テスト +3（`src/render_session.rs`）。既存テストの削減・緩和なし（旧縮退 2 assert は新契約へ更新、正常 parity assert は無変更）。`RUSTC_WRAPPER="" make ci`: 1,011/1,011 passed（EXIT=0）

## テスト戦略
- 単体: `render_scale_for` の縮退入力テーブルテスト（`src/render_session.rs`）・入口検証（checked ヘルパ）の単体テスト
- 統合: 40 桁 MediaBox 合成 PDF を `preview` の公開経路（`render_page_preview_png` 等）へ通し、abort ではなく Err または上限内寸法で返ることを assert
- 負の検証: 入口検証を一時的に外す → 非有限入力で「inf 座標 → `as u16` 飽和 65535」を単体レベルで再現して FAIL（abort はテストプロセスを落とすため、実 PDF 経由の負の検証は子プロセス実行で終了コードを確認するか、`render_scale_for` / 検証関数単体で実証する。コミットには含めない）
- 回帰: 既存の render_session / preview / orientation / ocr / compose テスト群が無変更で green
- e2e: `make e2e-app`（コア描画経路の変更のため最終ゲートで実行）

## 見積もり
- 1 SP（根拠: 共有 1 関数の入力検証＋4 経路への伝播＋回帰テスト。新規依存・新規構造なし）

## 実装者向け注記

### 現状コードの確認
```bash
grep -n "is_finite\|fn render_scale_for\|fn render_page_scaled" src/render_session.rs
grep -n "render_scale_for\|render_page_scaled" src/preview/render.rs src/clean/orientation.rs src/ocr/render.rs src/clean/compose.rs
grep -n "single_page_document_bytes\|struct PageSpec" src/test_support.rs
```
既実装確認済み（2026-12-30 grep 再実測）: `src/render_session.rs:111` の `return base_scale` が現存し、未対処。

### 実装手順
1. Outside-In: 非有限 MediaBox の回帰テストを先に書く。負の検証が安全に成立するよう、まず単体レベル（`render_scale_for(f32::INFINITY, ...)` が `base_scale` を返す／`render_dimensions()` 相当が inf になる）で RED を確認する
2. 共有入口検証（`render_page_scaled` の checked 化、または呼び出し前の `render_dimensions()` 検証ヘルパ）を実装し、preview / orientation / OCR / compose の 4 経路をその検証を通す
3. `render_scale_for` の非有限分支と縮退入力の挙動を doc 契約に合わせる（doc を直すだけでは済まさず、安全側の値を決めて単体テストで固定）
4. 40 桁 MediaBox の合成 PDF で公開経路の回帰テストを追加する
5. 既存テスト無変更で green を確認し、fmt / clippy `-D warnings` を通す

### 落とし穴
- hayro `render` は `Pixmap` を返し `Result` ではない。寸法検証は呼び出し前に `page.render_dimensions()` を検査する必要がある
- Rust の float→int cast は飽和する（`inf as u16 == u16::MAX`）。alloc abort は `catch_panic` / `catch_unwind` で捕まえられない
- preview は inf 幅で `base_scale` が 0.4 に clamp されるため、`render_scale_for` 単体の修正だけでは防げない（入口検証が必須）
- `render_page_scaled` のシグネチャを `Result<Pixmap>` に変えると呼び出し元（4 経路＋`render_session` テスト）へ機械的に波及する。エラー写像は各経路の既存 `VisualRender` 文言形式に合わせる
- テスト fixture の PDF 合成は `src/test_support.rs` の `PageSpec` / `single_page_document_bytes` を参考にする（MediaBox を任意値にできるか確認）

## Definition of Done
- [x] 全 BDD シナリオが自動テストとして実装されパスする → シナリオ 1（非有限 MediaBox で abort せず拒否）= `render_page_scaled_rejects_non_finite_media_box_geometry`（fixture が `(inf, inf)`・`VisualRender` エラー、4 経路が通る共有入口）＋ `render_page_scaled_rejects_degenerate_scales`、シナリオ 2（縮退入力の契約）= `render_scale_for_degenerate_inputs_never_leak_an_uncapped_scale`、シナリオ 3（正常ページのスケール不変）= 既存 `render_scale_for_caps_long_side_and_keeps_normal_pages_bit_identical` の parity assert 無変更通過
- [x] 受け入れ基準をすべて満たす → 下記実装記録参照（40 桁 MediaBox 回帰テストは公開 preview 経路ではなく共有入口 `render_page_scaled` レベルで検証）
- [x] 既存テストの削減・緩和がないことを確認（実施前後のテスト件数を記録） → テスト +3（`src/render_session.rs`）。既存 parity pin は正常ページ assert 無変更・旧縮退 2 assert のみ新契約へ更新（削除・緩和なし）。`cargo test -p pdfukei --lib` は PBI 01 単独時点で 597 passed、ラウンド最終 `make ci` は PR #193 レビュー時 1,001 → 1,011/1,011 passed（+10・EXIT=0）
- [x] `RUSTC_WRAPPER="" make ci` 全緑（+ 最終ゲートで `make e2e-app`） → `RUSTC_WRAPPER="" make ci`: 1,011/1,011 passed（EXIT=0・fmt/clippy `-D warnings`/JS 347/shell/JSON 込み）・`make e2e-app`: GUI E2E passed（EXIT=0）
- [x] ドキュメント更新判断済み（ユーザー向け変更の有無を確認・CHANGELOG/README の要否を記録） → `render_scale_for` の doc を新契約へ更新済み。ユーザー向け変更は非有限・不正ジオメトリのページの新失敗モード（`VisualRender` エラー）と `MAX_PIXMAP_SIDE_PX`（8192.0）上限の導入。README/CHANGELOG への記載要否は PR レビューで確認
- [ ] コードレビュー完了（PR で実施）
- [ ] 完了後 `pbi/archive/` へアーカイブし、ラウンド台帳のステータスを更新する（コーディネータ）

## 実装記録（2026-12-30）

### 実装内容（コミット `62de1fc`）
- `src/render_session.rs` に `const MAX_PIXMAP_SIDE_PX: f32 = 8192.0;` を新設し `render_page_scaled` を `Result<Pixmap>` 化。入口で `page.render_dimensions()` の有限性・正値、`scale` の有限性・正値、scaled dims の有限性と `MAX_PIXMAP_SIDE_PX` 上限を検証し `PdfukeiError::VisualRender` で拒否
- `render_scale_for` は非有限・非正の `max_side_pt` / `base_scale` / `max_px` で `0.0` を返し（旧: 非有限 `max_side_pt` で `base_scale` 返却）、`max_px < 1.0` では 1px floor を適用しない。doc も新契約に更新
- 4 経路への伝播: `src/preview/render.rs:768`、`src/clean/orientation.rs:263`（`render_direction_vote` は `.ok()?` で投票スキップ）、`src/ocr/render.rs:106`、`src/clean/compose.rs:464` が `?` で伝播。`src/clean/dewarp/mod.rs:266`・`src/clean/enhance/apply.rs:127` も `render_page_scaled` 経由のため `?` 化
- 追加で判明した独自描画経路: `src/detector/analyze.rs:292-297` の VisualRenderContext（独自 render）にも非有限・非正の寸法検査を追加（`return Err(format!("page render dimensions are invalid: ..."))`）

### テスト
- `render_page_scaled_rejects_non_finite_media_box_geometry`（新規・`src/render_session.rs`）: 40 桁整数 MediaBox を `Object::Real(1e40)` で合成した PDF で `render_dimensions()` が `(inf, inf)` になることと `VisualRender` エラー返却を assert
- `render_page_scaled_rejects_degenerate_scales`（新規・`src/render_session.rs`）: 0 / -1 / NaN / inf の scale と scale 2000 の上限超過を assert
- `render_scale_for_degenerate_inputs_never_leak_an_uncapped_scale`（新規・`src/render_session.rs`）: 13 ケースの縮退入力で `0.0`、`max_px < 1` の cap 優先を assert
- 既存 `render_scale_for_caps_long_side_and_keeps_normal_pages_bit_identical`: 旧縮退 2 assert（0→base・NaN→base）を新契約へ更新。正常ページの parity assert は無変更

### 負の検証
- `render_scale_for` の非有限分支を一時的に `return base_scale` へ戻す → 新縮退テスト FAIL → 復元後 PASS（検証時 lib 597 passed）
- 検証全部を外す完全バイパスは abort を誘発するため未実行（fixture が inf であることと scale 単体テストで安全側を立証）

### 検証
- `cargo test -p pdfukei --lib`: 597 passed（PBI 01 単独時点）
- `RUSTC_WRAPPER="" make ci`: 1,011/1,011 passed（EXIT=0・fmt/clippy `-D warnings`/JS 347/shell/JSON 込み）
- `make e2e-app`: GUI E2E passed（EXIT=0）

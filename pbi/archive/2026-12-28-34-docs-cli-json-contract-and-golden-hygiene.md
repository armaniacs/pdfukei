# PBI: CLI JSON 出力ドキュメントの同期 guard 導入と golden テスト衛生の確立

> ステータス: **DONE**（2026-12-28 実装・検証完了）
> ラウンド: アドバーサルコードレビュー是正（2026-12-28）— 台帳: [2026-12-28-00-backlog-adversarial-review.md](2026-12-28-00-backlog-adversarial-review.md)

## ユーザーストーリー
`--format json` を利用する開発者と CLI テストの保守担当として、docs/cli.html の JSON キー構成が実出力と機械的に同期され、golden テストが「何を pin しているか」を文書化された状態にしたい。なぜなら「実出力と突き合わせ済み」と明記したドキュメントが `text_layer` / `clean` を欠いたまま無検査で放置され、detector 調整で 9/11 の golden が一斉に落ちても失敗 diff から原因が読み取れない現状は、ドキュメントの信頼とテストの診断性を同時に損なっているから

## 優先度
- 台帳: PBI 34 docs cli.html 同期 guard と golden/e2e 衛生（発見 V2-1 / V2-3 / V2-8 / V2-9 / V2-10）
- 依存関係: **PBI 26（JSON 契約拡張・docs/cli.html 更新）と PBI 33（report.rs doc 整理）の後に実施必須**（docs/cli.html は PBI 26 と、src/report.rs は PBI 26・30・33 と、tests/e2e/e2e_cli.rs は PBI 26 とファイル重複するため台帳の直列化指定に従う）
- 分類: docs + テスト（docs/cli.html の内容修正は出力契約の記載を正しくするもので、CLI 出力自体は不変）

## 背景（レビュー確定事項・2026-12-28 HEAD `ed64379` で検証済み）

- V2-1: `docs/cli.html:478` は「実出力と突き合わせ済み」と明言しながら、`pages[]` のキー列挙（同 :478）に実出力の `split_axis` / `split_frac` / `top_half_blank` / `bottom_half_blank` を欠き、`text_layer`・`clean` キー全体が未記載（golden `tests/e2e/e2e_cli.rs:2327` が実出力に `"text_layer":{...}` を含み、`src/report.rs:390-395` の attach_optional_report_fields が text_layer / clean を出力）。英語版 `docs/en/cli.html:476` の #json-output も同様に `text_layer` への言及がない。`tests/guards/docs_site.rs:100-127` は options テーブルのみ検査し #json-output は無検査。JA/EN parity guard（docs_site.rs:50-66）も ids と commands のみで本文のキー列挙を比較しない。同期は `src/report.rs:12-14` の doc comment の手動指示のみに依存
- V2-3: `tests/e2e/e2e_cli.rs:2306-2376` の golden が「レポート契約」として detector テレメトリまで pin している（`min_col_stddev=0.00` / `page_stddev=94.81` は :2308-2309、σ 入り reason_text・`display_width:400.0` / `1000.0` 等 fixture ピクセル値は :2327）。detector の精度・文言調整や fixture 生成 PDF の変更で golden pin テスト 11 本中 9 本（構造 pin のみの `e2e_cli_golden_batch_success_bytes_are_pinned` :2471 と `e2e_cli_golden_batch_mixed_text_bytes_are_pinned` :2534 を除く）が一斉失敗し、失敗 diff が「report 組立の変更」と「検出の変更」を区別しない。pin 対象の区別は golden 定数やテストの doc comment に記録されていない
- V2-8: `"(1 spread(s) split)"` 等の文言が unit テスト（`src/report.rs:606` / :748 / :777 / :790）と golden（:2310 / :2323 / :2331-2333 / :2346-2347）の二層で同一句を pin し、文言改善の編集面積が倍増している。unit 側は golden に無い追加保護を提供していない
- V2-9: `tests/e2e/e2e_cli.rs:2273-2275` の `@@TMP@@` 正規化は `dir.to_str().unwrap()` の素の `.replace()` 一発で、「CLI が与えられたパスを canonicalize しない」（`src/output_policy.rs:102-107` に canonicalize なし・同 :129-132 の `resolved_identity` は重複入力検出専用で表示には使われない）現行仕様に依存する。tempdir の `/var` → `/private/var` 解決が表示に反映されると全 golden が崩壊する構造依存が doc 化されていない
- V2-10: `src/report.rs:11-12` は「serde_json's default map keeps the serialized key order stable」と default map 由来の安定を主張するが、実態は BTreeMap ソート順で、ワークスペースのどの依存も `serde_json/preserve_order` を有効化していない現状（cargo metadata で確認: schemars の `preserve_order` feature は自 crate の indexmap 由来で serde_json の feature を変更しない。serde_json の解決 feature は alloc/default/raw_value/std/unbounded_depth のみ）に依存する。transitive に有効化されると全 JSON のキー順が insertion order に変わり golden が全滅する前提が doc に記録されていない

## ビジネス価値
- docs/cli.html（JA/EN）が JSON 契約の正確な一次資料になり、`--format json` を利用するスクリプト作成者が誤ったキー一覧に基づいて壊れない（測定方法: 新 guard が docs のキー列挙と golden を突き合わせて全緑）
- golden 失敗時に「report 組立か検出か」が doc と失敗 diff から判別でき、detector 改善時のテスト修正コストが下がる（測定方法: golden doc comment に pin 対象の区別が記録される）
- 文言変更・JSON キー順変更・tempdir 解決変更という 3 つの脆い依存が文書化され、意図しない契約破壊がレビューと CI で捕捉される

## BDD受け入れシナリオ

```gherkin
Scenario: docs の #json-output が実出力のキー構成と一致する
  Given golden に pin された JSON 出力には pages[] の全キーと text_layer / clean オブジェクトが含まれる
  When docs_site guard が docs/cli.html と docs/en/cli.html の #json-output のキー列挙を golden と突き合わせる
  Then 実出力に存在する全キーが docs に列挙され docs にのみ存在するキーは無い

Scenario: tempdir パスの別名解決でも golden 比較は壊れない
  Given テンポラリディレクトリのパスは /var と /private/var のどちらの別名で表現されてもよい
  When golden_normalize が CLI 出力中の実行ディレクトリを @@TMP@@ へ正規化する
  Then 両方の別名が同一のプレースホルダに置換され golden テストは失敗しない

Scenario: unit テストの文言 pin が golden に一元化される
  Given report.rs の unit テストが golden と同一句を二重に pin している
  When golden が pin しない文言の保護のみを unit 側に残して重複 pin を削減する
  Then 文言変更時の修正箇所が golden 側に集約され全テストは green を維持する
```

## 受け入れ基準
- [x] docs/cli.html と docs/en/cli.html の #json-output を実出力と同期する（`pages[]` に `split_axis` / `split_frac` / `top_half_blank` / `bottom_half_blank` を追記、`text_layer`・`clean` オブジェクトの記載を追加、PBI 26 の追加キーも反映。「実出力と突き合わせ済み」の主張が真になる範囲に限定）
  - 実施: コミット a58ee9f。pages[] に 4 キー追記、`text_layer`（ドライラン限定・`pages` / `pages_with_text` / `total_output_pages`）と `clean`（`layer1_enabled` / `layer2_enabled` / `pages[]`・付与位置 3 パターン）を JA/EN 両方に記載。EN 版には PBI 26 の `panicked` / `panic_location` が未反映だったため再同期した（JA 版のみ更新済みだった）
- [x] `tests/guards/docs_site.rs` に #json-output のキー検査 guard を追加する（正本（SSOT）は golden JSON。docs のキー列挙と突き合わせ、report.rs doc との二重 SSOT にしない。JA と EN の両ページを検査）
  - 実施: コミット ce2f188。`json_output_docs_match_golden_keys`。SSOT は e2e_cli.rs の `GOLDEN_*_JSON` を include_str! で原文から復元（新規 SSOT ファイルを作らないため。from_str で復元して照合）。pages[] 段落は golden 19 キーと厳密一致、単発 dry-run 項目はトップレベルキーと厳密一致、バッチ系全キーと text_layer サブキーは言及必須、golden で生成されない条件付きキー（panicked / panic_location / clean）は言及の存在のみ検査
- [x] golden 定数と golden セクションコメント（tests/e2e/e2e_cli.rs:2261-2269）に pin 対象を記録する（構造 pin と detector telemetry pin の区別・失敗時の読み方）。可能なら telemetry をマスクした補助 assert を golden 改変なしで追加する
  - 実施: コミット ad66bea。セクションコメントに pin 分類の定義・9/11 の依存関係・失敗時の読み方を記録、全 golden 定数の doc comment に Pin class 行を追記。`e2e_cli_golden_structure_survives_telemetry_changes` を golden 改変なし（mask_telemetry で実行時マスク）で追加し、全 telemetry 依存 golden を独立に構造検証
- [x] report.rs unit テストのうち golden と同一句の文言 pin（:606 / :748 / :777 / :790 付近）を golden 側へ委譲して削減する（golden が pin しない文言・golden に無い出力経路の保護は全て残す。削減前後のテスト件数変化を記録し、失われた保護が golden 側で代替されることを明示）
  - 実施: コミット 7877754。4 箇所（Would process / Done / Failed / Batch サマリ）の完全一致 pin を値マッピング + ストリーム分離の確認に置換。lib テスト件数 572 -> 572（不変・関数削減なし）。代替: GOLDEN_SINGLE_DRY_RUN_TEXT / GOLDEN_BATCH_SUCCESS_TEXT / GOLDEN_BATCH_MIXED_TEXT_STDERR / GOLDEN_BATCH_MIXED_TEXT_STDOUT が同一句を byte pin。OCR 行・clean 警告・Metadata/Fallback 行・Text layer 非ゼロ文言・panicked 不変性・error 逐語性は全件維持
- [x] `@@TMP@@` 正規化を強健化する（`to_string_lossy` 化・`/var` と `/private/var` の別名吸収）と、「CLI が与えられたパスを canonicalize しない」仕様への依存を golden 側 doc comment に記録する
  - 実施: コミット ad66bea。to_string_lossy と slash 正規化は既存実装（PR #180）を維持したまま、`/var` 別名吸収のみ追加（長い別名を先に置換する順序固定・Windows 動作不変）。canonicalize 非依存の仕様依存を golden_normalize とセクションコメントの doc に記録。動作確認の小テストを追加
- [x] src/report.rs の doc comment に serde_json `preserve_order` 非有効化前提（現状は BTreeMap ソート順・transitive 有効化で全 JSON のキー順が insertion order に変わり golden 全滅）を明記し、README または .github/workflows/ci.yml のコメントにも輸出契約として記録する
  - 実施: コミット d33f0f7。report.rs モジュール doc に前提を明記（insertion order 相当の誤記は書かず現状の BTreeMap ソート順に限定）し、docs 更新忘れを guard が検出する形に寄せた。.github/workflows/ci.yml に輸出契約コメントを記録
- [x] CLI の出力（Text・JSON・stderr・exit code）と golden 期待値定数の byte は一切変更しない
  - 実施: golden 定数行の diff は 0（`git diff` に `^[+-]const GOLDEN` なし）。src/ の実装コードは doc comment とテストのみ変更。make ci 969 テスト全緑で e2e byte pin も含め確認

## テスト戦略

### E2Eテスト
- `tests/e2e/e2e_cli.rs` の golden 期待値（定数の byte）は無変更。golden 定数・セクションコメントに pin 対象（structure pin / detector telemetry pin）と失敗時の読み方を doc comment として追記する。可能なら telemetry をマスクした補助 assert（golden とは別に走る構造 assert）を追加し、telemetry 変更時に構造 pin が独立に green か確認できるようにする
- `golden_normalize` の強健化と、その動作（/var と /private/var の別名が同一プレースホルダに置換されること）を確認する小テストを同ファイルに追加する

### 統合テスト
- `tests/guards/docs_site.rs` に #json-output キー検査 guard を追加する。正本は golden JSON（`GOLDEN_SINGLE_DRY_RUN_JSON` / `GOLDEN_BATCH_DRY_RUN_JSON` 等を `serde_json::from_str` で復元）とし、docs の #json-output セクションに列挙されたキー集合と比較する（トップレベルキー・pages[] のキー・text_layer / clean の有無）。docs/cli.html（JA）と docs/en/cli.html（EN）の両方を検査する

### 単体テスト
- `src/report.rs` の unit テストから golden と同一句の文言 pin を削減する（golden が pin しない OCR 行・clean 警告・fallback 行等の assert は全て残す）。削減前後で `cargo test -p pdfukei --lib` の件数を記録する

## 実装アプローチ
- **Outside-In**: PBI 26・33 マージ後の実出力（golden + 実 CLI 実行）を SSOT として docs を同期して guard で固定し、その後 golden doc 化 → unit pin 削減 → 正規化強健化の順で内側へ進める
- **Red-Green-Refactor**:
  1. Red: #json-output 検査 guard を先に書き、現行 docs が text_layer / clean / pages[] の 4 キーを欠くことで失敗させる
  2. Green: docs（JA/EN）を同期して guard を通す
  3. Refactor: golden doc comment・unit pin 削減・正規化強健化・report.rs doc の前提記録
- 縦スライス順:
  1. ベースライン（テスト件数・全緑）と PBI 26 / 33 のマージ状態確認
  2. 実出力の採取: `--dry-run --format json` の実行結果と golden を突き合わせ、PBI 26 の追加キーを含む全キー一覧を作る
  3. docs/cli.html・docs/en/cli.html の #json-output 同期
  4. docs_site guard 追加
  5. golden doc comment（pin 対象の区別・失敗時の読み方・canonicalize 非依存の仕様記録）
  6. unit 文言 pin の委譲削減
  7. golden_normalize 強健化 + 小テスト
  8. report.rs doc 修正 + README または CI コメントへの輸出契約記録 + CHANGELOG.md
  9. `RUSTC_WRAPPER="" make ci`

## 見積もり
3 SP（要チームでの見積もり）

## 技術的考慮事項
- 依存関係: PBI 26 → PBI 33 → 本 PBI の順（台帳の直列化指定）。docs/cli.html と tests/e2e/e2e_cli.rs は PBI 26 と、src/report.rs は PBI 26・30・33 と重複するため、本 PBI で触る範囲を docs・doc comment・テストに限定する
- テスタビリティ: golden 定数は Rust 文字列リテラルなので guard からは `serde_json::from_str` で復元する。HTML パースは既存 docs_site.rs の `attrs` / split ベースの素朴パースに合わせ、キー列挙はバッククォート区切りの列挙（`:478` の `pages[]` 段落と `<ul>` 各項目）を対象にする
- 非機能要件: CLI 出力・exit code・golden 期待値は byte-identical。docs は出力契約の記述修正のみで CLI 動作・バイナリに影響しない

## 実装者向け注記

### 現状コードの確認（フェーズ0実施済み 2026-12-28）
実行した確認:
```bash
rg -n "text_layer|clean" docs/cli.html docs/en/cli.html
rg -n "id=\"json-output\"" docs/cli.html docs/en/cli.html
rg -n "fn e2e_cli_golden|GOLDEN_" tests/e2e/e2e_cli.rs
rg -n "spread\(s\) split|succeeded, |Done: " src/report.rs
rg -n "golden_normalize" tests/e2e/e2e_cli.rs
cargo tree --workspace --edges features --format "{p} [{f}]" | grep "serde_json v"
```
確認結果:
- #json-output は docs/cli.html:476-485 と docs/en/cli.html:476-485。両方とも text_layer / clean の記載がなく、JA :478 の pages[] 列挙に split_axis / split_frac / top_half_blank / bottom_half_blank がない
- golden pin テストは 11 本。GOLDEN_BATCH_SUCCESS_TEXT と GOLDEN_BATCH_MIXED_TEXT_* を使う 2 本のみ detector 由来の値を含まず、残り 9 本が direction_reason 文言・σ テレメトリ・fixture ピクセル値に依存
- report.rs:606 / :748 / :777 / :790 の unit pin は golden（:2310 / :2323 / :2331-2333 / :2346-2347）と同一句を含む
- serde_json の解決 feature に preserve_order は含まれない（schemars の preserve_order は自 crate の indexmap 由来で serde_json には波及しない）

### 実装手順
1. ベースライン取得（テスト件数・全緑）と PBI 26・33 のマージ確認
2. docs 同期（JA/EN・PBI 26 の追加キー込み）
3. docs_site guard 追加（golden JSON 正本）
4. golden doc comment（pin 対象の区別・失敗時の読み方・canonicalize 依存の記録。必要なら golden 改変なしの補助 assert）
5. unit 文言 pin の委譲削減
6. golden_normalize 強健化 + 小テスト
7. report.rs doc 修正（preserve_order 前提）+ README または CI コメント
8. CHANGELOG.md の Unreleased へ docs 更新の記載
9. `RUSTC_WRAPPER="" make ci`。コミットは git 個別 add・Conventional Commits（日本語・本文は「なぜ」）。docs と guard とテスト整理は意味単位で分けると競合時のリバートが容易

### 落とし穴
- docs は JA/EN 2 ページあり、片方だけ直しても `japanese_and_english_pages_match`（ids と commands のみ比較）は通ってしまう。必ず両方更新する
- PBI 26 が docs/cli.html と e2e_cli.rs の golden を先に更新する。本 PBI を先に着手すると 26 と競合する（台帳どおり 26・33 の後で開始し、26 の差分に再同期する）
- guard の SSOT を二重化しない: report.rs doc と golden を両方正本にしない。golden を正本とし、report.rs:12-14 の手動指示は「docs 更新忘れを guard が検出する」形に寄せる
- golden 定数の byte は変更しない。telemetry の分離・マスクによる golden 改変は本 PBI の範囲外（改善は doc 化と golden を改変しない補助 assert で行う）
- `golden_normalize` の別名吸収は Windows パス（バックスラッシュ・ドライブレター）を壊さない。既存の素の文字列 replace の挙動を保ったまま macOS の /var 系エイリアスの吸収だけを追加する
- serde_json キー順の記述は「現状は BTreeMap ソート順である・preserve_order 非有効化が前提」に限定する。insertion order を期待する文言に書き換えない（V2-10 の主張自体が insertion order 相当の誤記）
- unit pin の削減で保護を失わない: golden が pin しない出力（OCR 行・clean 警告・fallback 行等）の assert は残す。削減対象は golden と同一句の pin のみ

## Definition of Done
- [x] 全 BDD シナリオが自動テストとして実装されパスする
  - 実施: シナリオ 1（docs と golden のキー一致）= `json_output_docs_match_golden_keys`、シナリオ 2（/var 別名でも golden が壊れない）= `golden_normalize_absorbs_macos_var_aliases_into_one_placeholder`、シナリオ 3（unit pin の golden 一元化）= 削減後の `text_lines_keep_done_batch_and_failed_wording` 等が全 green のことで検証
- [x] 受け入れ基準をすべて満たす（CLI 出力・golden 期待値の byte-identical を含む）
- [x] `RUSTC_WRAPPER="" make ci` が全緑
  - 実施: 969 tests run: 969 passed, 0 skipped（fmt / clippy `-D warnings` / JS・Python・shell・JSON 検査込み）
- [x] ドキュメント更新済み（docs/cli.html・docs/en/cli.html・src/report.rs の doc comment・README または CI コメント・CHANGELOG.md を含む）
- [ ] 完了後 `pbi/archive/` へアーカイブし台帳のステータス表を更新する

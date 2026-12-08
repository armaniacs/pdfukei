# PBI: load / analyze パイプラインの重複解消

## 優先度

- 順位: 2位
- RICE: 5.3（Reach 8 / Impact 2 / Confidence 1.0 / Effort 3）
- 根拠: 分割・dry-run・GUI検査の毎回経路であり、重複実装の乖離を構造的に解消する
- 依存: C1の後に実施すること（出力解決の呼び出し位置確定のため）

## ユーザーストーリー

PDF利用者として、dry-runの表示と実分割の結果が常に一致してほしい。なぜなら、事前確認と異なる分割結果が出ると、やり直しや確認の手間が発生するからである。

開発者として、load から analyze までの一連の処理を単一のパイプラインにまとめたい。なぜなら、同じ処理の重複実装を保守し続けると、片方の修正がもう片方に反映されない乖離が生じるからである。

## 背景

確認済み事実のみを記載する。

- `src/splitter.rs:151-182` は `load_mem` → `get_pages` → `resolve_page_info` → `metrics` → `to_detector_config` → `analyze_document` の順で処理する。
- `src/preview.rs:73-103` は前半の処理を `read_page_effective_box` / `read_page_rotation` の直接呼び出しで再実装している。
- `src/splitter.rs:338-381` の `resolve_page_info` は継承属性の物化を含む完全版であり、preview側の軽量版とは実装が異なる。
- エラーメッセージ文言に差がある: `src/splitter.rs:343-350` と `src/preview.rs:87-92`。

## BDDシナリオ

### Scenario 1: dry-runと実分割の判定が一致する

```gherkin
Given 同一の入力PDF
When dry-runを実行し、次に実分割を実行する
Then 両者のページ判定結果（単ページ / 見開き / 検出不能）がすべて一致する
```

### Scenario 2: 共通パイプライン経由でanalyzeされる

```gherkin
Given 共通化されたload / analyzeパイプライン
When 分割処理とpreview処理がパイプラインを呼び出す
Then 両者が同じ`resolve_page_info`の結果を受け取り、同じ`analyze_document`入力を構成する
```

### Scenario 3: エラー条件の扱いが一致する

```gherkin
Given ページ情報の解決に失敗する入力PDF
When 分割処理とpreview処理を実行する
Then 両者が同じエラー分類で失敗する
```

## 受け入れ基準

1. 分割結果の挙動不変であること（出力PDFのバイト列に変更がないこと）。
2. `splitter`と`preview`が重複した前半処理を持たず、共通のload / analyzeパイプラインを呼び出すこと。
3. 継承属性の解決は`resolve_page_info`の完全版に一本化されること。
4. エラーメッセージ文言の差が解消され、単一の発生源に統一されること。
5. parityテストまたはgoldenテストを実装より先に書き、dry-runと実分割の一致を保証すること。
6. 既存の`tests/architecture_guard.rs`、`tests/cli_help_parity.rs`および`make ci`がすべて通ること。

## テスト戦略

- Outside-Inの方針で、まず受け入れレベルのparityテストを書く。
- テスト内容:
  - dry-run結果と実分割結果のページ判定一致テスト。
  - 代表的な入力PDFに対するgoldenテスト（出力バイト列の同一性確認）。
  - 継承属性を含むPDFに対する`resolve_page_info`一本化の回帰テスト。
  - エラー系入力に対する分割 / previewのエラー分類一致テスト。
- 実装後に`make ci`（fmt / clippy `-D warnings` / test / e2e相当）を流す。ただし本PBIの作業範囲はPBI作成のみであり、実装・検証は後続タスクで行う。

## 見積もり

- 3SP

## DoD

- [x] 共通load / analyzeパイプラインが存在し、`splitter`と`preview`がそれを利用している。
- [x] 分割出力のバイト列が変更前と同一である。
- [x] parity / goldenテストが先に書かれ、CIで通っている。
- [x] `make ci`がすべて通っている。
- [x] `README.md`・`CHANGELOG.md`に必要な更新が反映されている（ユーザー向けの挙動変更がある場合のみ）。

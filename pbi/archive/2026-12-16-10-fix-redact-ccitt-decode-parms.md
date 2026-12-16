# PBI: CCITT 再エンコードで未対応 DecodeParms を検証し BlackIs1 を保持する

ステータス: 実装済み（2026-12-16 コードレビュー指摘対応）

優先度: コードレビュー指摘対応 / 見積 1 SP / type: `fix`

## ユーザーストーリー

保守担当として、CCITT 画像を再エンコードしても元の表示・解釈フラグを壊さないようにしたい。なぜなら再エンコードにより未対応のフラグを黙って落とすと、別のビューアで表示が崩れるから。

## ビジネス価値

CCITT の未対応フラグ（EndOfLine / EncodedByteAlign / EndOfBlock false / DamagedRowsBeforeError）はエラーにし、BlackIs1 は保持する。

## BDD受け入れシナリオ

```gherkin
Given `BlackIs1 true` の CCITT G4 画像を含む PDF
  When `--redact-hidden` で分割する
  Then 出力の DecodeParms に `BlackIs1 true` が保持される

Scenario: 未対応フラグを黙って捨てない
  Given `EncodedByteAlign true` の CCITT G4 画像を含む PDF
  When `--redact-hidden` で分割する
  Then 未対応フラグを示す理由つきエラーになる
```

## 受け入れ基準

- [x] `BlackIs1` を新しい DecodeParms に保持する（検証付き）
- [x] 未対応フラグを検出したら `PdfukeiError::Redact` を返す
- [x] BlackIs1 保持と未対応フラグ拒否の回帰テストを追加する

## テスト戦略（t_wadaスタイル）

統合: CCITT テストで BlackIs1 保持・EncodedByteAlign true 拒否を検証する。
既存: G4 クロップの画素一致テストを維持する。

## 実装アプローチ

- Outside-In: E2E/統合テストで失敗を確認してから実装修正
- Red-Green-Refactor で `tests/redact_hidden.rs` の回帰テストを追加
- 既存の `make ci` を最終ゲートで実行

## 見積もり

1 SP

## 技術的考慮事項

`fax` は標準 G4 を出力するため、それと整合しない `DecodeParms` フラグは変換せず拒否する。

## 実装者向け注記

### 現状コードの確認

```bash
grep -n "redact" src/redact.rs src/splitter.rs
grep -n "fn " tests/redact_hidden.rs
```

実装済み: `ccitt_redact_stream` でフラグ検証と BlackIs1 保持を追加した。

### 落とし穴

- BlackIs1 は表示解釈の反転に関わるので保持する。EncodedByteAlign/EndOfLine を無視するとビットストリーム解釈がずれる恐れがある。
- 回帰テストは「非表示側の色が残らない」だけでなく、失敗すべきケースが成功扱いにならないことも確認する。

## Definition of Done

- [x] 全 BDD シナリオが自動テストとして実装されパスする
- [x] `make ci` が通る
- [x] ドキュメント（必要な場合）を更新済み
- [x] コードレビュー完了

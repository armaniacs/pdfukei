# PBI: 湾曲補正トレース 1,802 行モノリスを段階分割する

> ステータス: **DONE**（2026-12-26 大局的コード改善ラウンド C5・`RUSTC_WRAPPER="" make ci` 752 tests green）

## ユーザーストーリー
湾曲補正アルゴリズムを保守する開発者として、`src/clean/dewarp/trace.rs` の巨大な関数群をアルゴリズム段階ごとのモジュールに分けて読み解きたい、なぜなら現在は境界検出・トレース・メッシュ推定・テストが 1 ファイル 1,802 行に混在し、変更時の影響範囲が追いにくいから

## 優先度
- 順位: 6。RICE 0.60（Reach=6 / Impact=1 / Confidence=0.50 / Effort=5.0）

## ビジネス価値
- 振る舞い・公開 API・閾値・出力メッシュを一切変えずに、`trace.rs` を段階ごとのサブモジュール（例: 境界/行検出、トレース追跡、メッシュ推定、テスト）へ分割し、`trace.rs` を調整役へ縮小する
- テストを `#[cfg(test)]` サブモジュールまたは隣接ファイルへ整理し、`cargo test` の回帰で同一性を担保する

## 受け入れ基準
- [x] `src/clean/dewarp/trace.rs` の公開・`pub(crate)` API と関数シグネチャ、定数閾値、アルゴリズム手順を変更しない
- [x] アルゴリズム段階ごとのサブモジュールへ分割し、`trace.rs` はモジュール宣言と再エクスポート／調整に縮小する
- [x] 既存の湾曲補正テストが無変更（または配置移動のみ）で全パスし、出力メッシュの数値一致が保たれる
- [x] `src/clean/dewarp/mod.rs` からの参照と `src/clean/dewarp/tests` 等の既存テストに回帰なし
- [x] `RUSTC_WRAPPER="" make ci` が全緑

## テスト戦略
- 既存の湾曲補正単位・統合テストをそのまま回帰させ、`cargo test --workspace` / `make ci` で確認

## Definition of Done
- [x] 受け入れ基準を満たし、ビルド・全テストがパス
- [x] `RUSTC_WRAPPER="" make ci` が全緑
- [x] 完了後 `pbi/archive/` へアーカイブし台帳・INDEX を更新

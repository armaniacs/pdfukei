# PBI: GUI 投機実行（バックグラウンド先読み・協調キャンセル・途中合流）

## ユーザーストーリー
PDF をアプリに登録したあと、細かい手動調整をせず AUTO 設定のまま「分割を実行」を押すことが多い利用者として、待ち時間中に裏側で分割・清書・ローカル OCR を先読み処理しておいてほしい、なぜなら「分割を実行」ボタンを押した瞬間の待ち時間を大幅に短縮し、それでいて設定を変えた場合や外部通信が絡む場合も安全に動作してほしいから

## 優先度
- 順位: 07 / 07
- RICEスコア: 4.5（Reach=8 / Impact=2 / Confidence=0.85 / Effort=3）
- 根拠: PBI-06 までの全パイプラインを GUI のアイドル時間で投機実行し体感速度を引き上げる仕上げスライス

## ビジネス価値
- PDF 登録〜確認の数秒間で重い処理（Layer 1 / Layer 2 / ローカル OCR）を先行完了でき、「分割を実行」押下からファイル保存までの実待ち時間を劇的に短縮できる（After プレビュー表示も高速化）
- 測定方法: 指紋一致時のキャッシュヒット即保存、進行中ジョブへの重複なし途中合流、設定変更時の協調キャンセル、出力先ディレクトリ未汚染、外部通信ゼロが結合・単体テストで検証されること

## BDD受け入れシナリオ

```gherkin
Scenario: PDF 登録後に裏で投機実行を完了し、実行ボタン押下で即保存できる
  Given ユーザーが PDF をドロップして解析完了後、300ms 以上設定を変更せずにいる
  When  「分割を実行」ボタンを押す
  Then  既に投機キャッシュが Ready なら再計算せずに原子的保存（save_split_document）だけが即実行される
  And   押下前にはユーザーの出力先フォルダへ一切ファイルや一時ファイルが作られない

Scenario: 投機実行の途中で「分割を実行」を押してもやり直さず合流できる
  Given バックグラウンド投機ワーカーが全 10 ページ中 6 ページ目まで処理中である
  When  ユーザーがそのまま同じ設定で「分割を実行」を押す
  Then  進行中のワーカーを破棄せず実行中のジョブへ合流（join）し、残りページだけを完了して保存する

Scenario: 設定変更や削除・外部通信設定時の安全なキャンセルと除外が働く
  Given バックグラウンド投機実行が走っている、または OpenAI 互換 API／未取得 OCR モデルダウンロードが有効になっている
  When  ユーザーが白地化設定・ページ上書きを変更するかファイルをキューから削除する（あるいは外部通信が伴う段階に入る）
  Then  設定変更・削除時は即座にキャンセルフラグが立って破棄され、デバウンス後に新しい設定で再実行される
  And   外部 AI 通信やモデルの初回ダウンロードは投機実行されず、「分割を実行」押下時にのみ実行される
```

## 受け入れ基準
- [ ] `src/speculative.rs`（コア層）に `SpeculativeKey`（正規化パス・ファイルサイズ・更新時刻 mtime・オプション SHA-256 指紋）、`SpeculativeCache`（最大 2 ファイル / 推定メモリ 256MB の LRU 上限）、`AtomicBool` 協調キャンセル、および `take_or_join` 合流機構を実装する
- [ ] `src/splitter.rs`・`src/clean/mod.rs`・ローカル OCR 呼び出しがページ境界で `cancel: Option<&AtomicBool>` を検査し、キャンセル時は `PdfukeiError::CleanCancelled` で速やかに終了して一時データを破棄する
- [ ] 投機ワーカーは専用 `rayon::ThreadPool`（スレッド数 = `(論理コア数 / 2).max(1)`）上で実行し、UI 操作とプレビュー描画の応答性を妨げない
- [ ] 外部ネットワーク通信（`openai-compat` 呼び出し、およびローカルキャッシュにモデルが揃っていない状態の OCR ダウンロード）は一切投機実行しない
- [ ] 投機実行完了前またはキャンセル時に出力先ディレクトリへファイルを一切生成せず、ファイル削除・ウィンドウ終了時にキャッシュを即解放する
- [ ] PBI-06 の「After プレビュー表示」が `SpeculativeCache` のキャッシュ済みページ結果／描画画像を再利用し、二重計算を行わない
- [ ] `docs/guide.html`・`docs/en/guide.html`・`CHANGELOG.md` を更新し、`make ci`（`e2e-gui` 含む）が全緑で通る

## テスト戦略（t_wadaスタイル）

### E2Eテスト
- `./scripts/e2e-gui.sh` スモーク検証、および JS キュー操作・デバウンス呼び出しの構文/単体検証。

### 統合テスト
- `src/speculative.rs` 結合テスト:
  - 指紋一致時の即取り出し＆出力先フォルダ未汚染（一時ディレクトリ内のファイル一覧が保存呼出まで空）検証
  - 実行中ジョブへの `take_or_join` 合流（実処理カウント `== 1` 回のみで二重実行しないこと）
  - 設定変更後の別指紋によるキャンセル＆再実行検証
  - 3 件連続投入時の LRU 2 ファイル / 256MB 上限解放検証
  - 外部通信モック（`openai-compat` または未取得モデル）指定時に投機ワーカーが外部接続を一切発生させないこと（ローカル接続カウント `== 0`）の検証

### 単体テスト
- `SpeculativeKey` ハッシュがオプション変更・mtime 変更・ページ上書き変更に敏感であること、一方で `output_dir` や `force` のみの変更では有効キャッシュを無駄に破棄しないことの境界テスト。
- ページ境界キャンセル（`AtomicBool` を途中で `true` にすると即 `CleanCancelled` を返す）テスト。

## 実装アプローチ
- **Outside-In**: まず「出力先未汚染・合流 1 回実行・設定変更キャンセル・LRU 破棄・外部通信ゼロ」の結合テストを `src/speculative.rs` 向けに書き、次にコア実装 → `gui/src-tauri/src/main.rs` 接続 → `gui/dist/app.js` 300ms デバウンス呼び出しの順に実装する
- **Red-Green-Refactor**: `gui/src-tauri` にキャッシュロジックを書かず、状態機械と LRU 管理を丸ごと `src/speculative.rs`（`pdfukei` コア）へ寄せて I5 共有不変条件を守る

## 見積もり
8 SP（要チームでの見積もり）

## 技術的考慮事項
- 依存関係: PBI-06（GUI 清書統合・`render_cleaned_page_preview`）完了後に着手。詳細設計 Section 1, 2.4, 6.2 を参照
- テスタビリティ: 投機エンジン本体を Tauri の `AppHandle` 非依存な `src/speculative.rs` に置くことで、`cargo test` で全シナリオを高速・決定論的にテストできる
- 非機能要件: `tests/architecture_guard.rs` の I5（ロジック共有）および I7（無許可ネットワーク通信禁止）に完全適合する

## 実装者向け注記

### 現状コードの確認
```bash
grep -rn "process_single_file\|build_backend_with_progress\|spawn_blocking" gui/src-tauri/src/ src/
```
確認済み事実: `gui/src-tauri/src/main.rs` の `process_single_file` が `split_pdf_bytes` → OCR → 透明テキスト埋め込み → AI メタデータ → `save_document` を順に実行している。この前半（ローカル完結ステップ）を共通関数化し、通常実行と投機実行で共有すること。

### 実装手順
1. `src/speculative.rs` の結合テスト（合流・キャンセル・LRU・外部通信ゼロ）を失敗状態で作成する
2. `src/splitter.rs` と `src/clean/mod.rs` に `cancel: Option<&AtomicBool>` 協調中断を追加する
3. `src/speculative.rs` の指紋生成・LRU キャッシュ・抑制並列プール・`take_or_join` を実装してテストをグリーンにする
4. `gui/src-tauri/src/main.rs` に Tauri managed state と `schedule_speculative_job` / `cancel_speculative_job` / `get_speculative_status`・After プレビュー流用・`process_batch` 合流を接続する
5. `gui/dist/app.js` / `queue.js` に 300ms デバウンス投機トリガとキャンセル呼び出しを追加し、`gui/tests/`・`docs/**/guide.html`・`CHANGELOG.md` を更新して `make ci` を通す

### 落とし穴
- `output_dir` や `force`（上書き許可）の切り替えで重い分割・清書・OCR 投機キャッシュを無効化しないよう、指紋に含める範囲を「PDF コンテンツを生成する入力＋オプション」に限定すること
- ユーザーがキューからファイルを削除したままキャッシュが `256MB` 握り続けないよう、`cancel_speculative_job` でキーに一致する LRU エントリも即時除去すること
- OCR モデルがローカル未取得（`!ocr_model_ready_locally`）のときに投機実行でモデルダウンロードを走らせないよう、必ずローカル存在チェックを先に行うこと

## Definition of Done
- [ ] 全 BDD シナリオが自動テストとして実装されパスする
- [ ] 投機実行の 4 不変条件（出力副作用ゼロ・外部通信ゼロ・キャンセル＆途中合流・LRU リソース上限）がすべて自動テストで検証されている
- [ ] `make ci`（`e2e-gui` 含む）が全パスする
- [ ] コードレビュー・リファクタリング完了
- [ ] `docs/guide.html`・`docs/en/guide.html`・`CHANGELOG.md` 更新済み

# PBI: Layer 2 ワーカー境界を堅牢化する（キャンセル伝播・panic 位置引継ぎ・並列 SR の credit/panic 中断）

> **ステータス**: **READY**
> **ラウンド**: 大局的コード改善ラウンド7（2026-12-31）― 台帳: [2026-12-31-00-backlog-holistic-improvement.md](2026-12-31-00-backlog-holistic-improvement.md)

## ユーザーストーリー
重いスキャン PDF を `--clean`（Layer 2）や `--super-res` 付きで処理する利用者として、キャンセルしたら速やかに止まり、ワーカースレッド内の panic が原因のときは原因位置がそのままエラーに残り、巨大な PDF でもメモリが際限なく増えず、途中失敗で処理を無駄に完走しないでほしい。なぜなら 現状は Layer 2 の renderer/encoder ワーカーが cancel を一切見ず、ワーカー panic の位置は TLS の都合で消え（`location: None`）、並列 super-res は無制限バッファと abort 未伝播で全ページを完走してから落ちるから

## 優先度
- 台帳: PBI 11（実行順 4 / RICE 8.0: R8 I2 C1.0 E2 / 出所: 堅牢性・構造レビュー 候補1）
- 依存関係: なし（`src/clean/enhance/apply.rs` / `src/panic_guard.rs` のみ。バッチ B1、PBI 19・21 は `apply.rs` を共有するため本 PBI の後）
- 分類: fix
- Confidence 1.0: 対象箇所・失敗モード・不変条件がソース上で確定している

## 背景（現状と file:line）
- 直列 Layer 2 の専用 renderer ワーカー（src/clean/enhance/apply.rs:446-472）は `Layer2PageSession::render_page` をループするだけで `check_cancel` を一切見ない。encoder ワーカー（src/clean/enhance/apply.rs:481-486）も `encode_rx.recv()` → `encode_prepared_layer2_page` のループのみで cancel 確認がない。メインスレッドは page 境界（:499, :501, :508, :510）でしか cancel を見ないため、巨大ページの描画中・エンコード中は cancel 後も作業が続き、renderer は次のページの描画に先行する
- renderer/encoder の `join()` は成功・エラー経路で `resume_unwind(payload)` する（:573-580）が、panic 位置はスレッドローカルの `LAST_PANIC_LOCATION`（src/panic_guard.rs:75-99）に記録され、`catch_panic`（:118-142）は自分自身のスレッドのスロットしか読まない。そのためワーカー panic をメインで再 throw して外側の `with_panic_contained`（src/main.rs:326-332）が `PdfukeiError::Panic` に変換しても `location` は `None` になる（`panic_guard.rs:55-64` の誤帰属回避ポリシーによる既知の帰結。位置引継ぎの明示 API がない）
- 直列のメイン処理が panic した場合（例: `prepare_rendered_page` 内の super-res バックエンド panic）、`pipeline_outcome` 生成クロージャの unwinding で `join()`（:573-580）に到達せず、`renderer` / `encoder` の `JoinHandle` は detach される。ローカル channel の drop でワーカーはいずれ終了するが、join されず後始末の完了を待たない
- 並列 super-res パス（src/clean/enhance/apply.rs:674-951）:
  - producer→worker は `sync_channel(1)`（:809）で絞られるが、worker→main は無制限 `mpsc::channel()`（:811）で、main は到着順に `res_rx.recv()` して完了順で `pending`（:757）へ溜め、`:783-800` で先頭スロットが揃うまで commit しない。先頭ページが遅いと他ページの完了結果が `pending` と無制限チャネルに O(ページ数) で溜まり、worker は信用枠なしで次ページを引き続ける（バックプレッシャ不成立）
  - worker は `catch_unwind` を持たず（:849-880）、panic は scoped thread の終了時に伝播する。`aborted`（:807）は `Err` 結果時（:872-874）と producer/main のエラー時（:822, :841, :867, :889, :895, :913）にしか立たず、panic 時は立たない。producer は残り全ページを描画し続け、他 worker も残りを完走してから scope 終了時に main で再 unwind するため、処理が丸ごと無駄になり、位置も（同じ理由で）失われる
- 並列パスの producer（:830）と worker（:866）と main（:888）には既に cancel チェックがあるが、panic 中断・credit 制御はない
- 正常系の出力 PDF・DTO・進捗順序（直列は commit 順 :649-652、並列は完了順 :899-902）・エラー型（`CleanCancelled` / `CleanEncode` / `SuperResInference` / `PdfukeiError::Panic`）は現行契約として維持する必要がある

## ビジネス価値
- キャンセルと失敗が速やかに伝わり、無駄な完走やメモリ肥大を防ぐ。長時間の clean/super-res で停止応答が良くなり、巨大 PDF でも O(ページ数) のバッファ蓄積が抑えられる（測定方法: cancel 注入・panic 注入・多ページ時 pending/in-flight 上限のテストで検証）
- ワーカー panic が起きたとき、構造化エラーの `location`（CLI JSON の `panic_location` / GUI エラーメッセージ）に実際の panic 位置が残り、原因調査ができる（測定方法: ワーカースレッド内で panic させ、外側の `catch_panic` が返す `PdfukeiError::Panic { location: Some(..panic 発生ファイル..) }` を assert）
- 正常系出力・進捗順序・エラー文言は不変で、既存の golden・統合テスト・CLI E2E をそのまま通す

## BDD受け入れシナリオ

```gherkin
Scenario: 直列 Layer 2 の renderer / encoder が cancel を観測して停止する
  Given cancel フラグ付きで複数ページの Layer 2（clear または super-res）を直列実行している
  And フラグは処理開始後に別スレッドから立てられる
  When renderer または encoder が次のページに着手する
  Then ワーカーは次のページの描画・エンコードを行わずに終了し、呼び出し元は既存の CleanCancelled エラーを受け取る
  And 正常系（cancel なし）の出力 PDF バイト・DTO・進捗順序は現行と同一である

Scenario: ワーカースレッドの panic 位置がメインスレッドへ引き継がれる
  Given 直列 Layer 2 または並列 super-res のワーカースレッド内で panic が発生する
  When メインスレッドが join して panic を再 throw し、外側の catch_panic が PdfukeiError::Panic に変換する
  Then location はメインスレッドの再 throw 位置ではなく、ワーカースレッドで panic した src/...:line:col を指す
  And メッセージ文言・Display 表記・panic の再 throw 契約（エラー型不変）は現行どおりである

Scenario: 並列 super-res は credit 制で in-flight と pending を上限内に抑える
  Given 複数ページの並列 super-res 実行で、先頭ページの処理が他ページより遅い
  When 後続ページの結果が先に上がる
  Then 未 commit の完了結果と in-flight ページ数は設定した credit 上限（例: workers + 1 以上）を超えない
  And 先頭ページの完了後に全ページが順序どおり commit され、正常系の出力 PDF バイト・DTO・進捗順序は現行と同一である

Scenario: 並列 super-res のワーカー panic で他ページを完走せず中断する
  Given 複数ページの並列 super-res で 1 つの worker が panic する
  When その worker が panic する
  Then aborted が立てられ、producer と他 worker は残りページを処理せず終了する
  And メインスレッドは保存された panic payload を再 throw し、外側の catch_panic が元の位置付き PdfukeiError::Panic を返す
```

## 受け入れ基準
- [x] 直列 renderer ワーカー（src/clean/enhance/apply.rs:446-472）と encoder ワーカー（:481-486）が cancel フラグを参照し、ページ境界（および renderer の送信前）で `check_cancel` 相当を確認して `CleanCancelled` で止まる（エラー型・文言は既存 `check_cancel` と同一）
- [x] `src/panic_guard.rs` にワーカー panic の位置をメインへ引き継ぐ補助 API（例: ワーカー側で payload と位置を捕捉し、メイン側で位置を TLS スロットへ復元して `resume_unwind` する）を追加し、直列・並列のワーカー join 経路（:573-580 / :849-880）がこれを使う。スレッド間で位置を勝手に混ぜない既存ポリシー（`panic_positions_never_cross_thread_boundaries` テスト :237-268）は維持する
- [x] 直列パスのメイン処理が panic で unwinding する場合でも、channel を閉じて renderer/encoder を join する RAII ガード（または scoped thread 化）を導入し、ハンドルを detach しない。unwinding 中の二重 panic は起きない
- [x] 並列 super-res（:674-951）に credit 制バックプレッシャを導入し、未 commit の完了結果（`pending` + 結果チャネル）と in-flight ページ数が上限以内に収まる。上限はワーカー数以上で、先頭スロットが必ず配送済みになるためデッドロックしない
- [x] 並列 worker（:849-880）が panic を捕捉して `aborted` を立て、payload と panic 位置を保存して速やかに抜ける。producer・他 worker・main は残りページを完走せず終了し、スコープ終了後にメインで保存 payload を位置付きで再 throw する
- [x] 正常系の出力 PDF バイト・DTO・進捗コールバック順序（直列は commit 順 :649-652、並列は完了順 :899-902）・エラー型・エラー文言・CLI/GUI 契約は不変（既存テスト・golden で確認）
- [ ] 追加テストで 4 シナリオ（直列 cancel 伝播 / ワーカー panic 位置引継ぎ / 並列 credit 上限と完走 / 並列 panic 中断）を検証し、負の検証（各修正を一時無効化して FAIL）を実施する
- [x] 既存テストの削減・緩和がない（実施前後のテスト件数を記録）

## テスト戦略
- 単体（src/panic_guard.rs）: ワーカースレッド panic → 補助 API → メインで再 throw → `catch_panic` の `location` がワーカー panic サイトを指すこと、payload メッセージとエラー文言が不変であることをテスト。既存のスレッド境界ポリシーテストが無変更で通ることを確認
- 単体（src/clean/enhance/apply.rs）: cancel フラグを立てた状態で直列 pipeline を回し、renderer/encoder が次ページを処理しないこと（呼び出しカウンタ／モックで検証）と `CleanCancelled` を返すことをテスト。panic する super-res モックや worker クロージャ注入で、直列 RAII join と並列 abort・位置引継ぎを検証
- 並列 credit の検証: 先頭ページだけ遅延させるテスト用 super-res バックエンドで、`pending` 件数と in-flight 数が上限以内であること、完走後に全ページ commit・進捗順序が現行どおりであることを assert。上限超過時にデッドロックしないことも watchdog 付きで確認
- 統合: 既存の `tests/integration/clean_layer2.rs` / `clean_super_res.rs` の正常系出力が不変であること。cancel・panic は CLI e2e の既存契約（`panic_location` キーの有無・文言）に影響しないことを確認
- 負の検証: 各修正（renderer/encoder の cancel チェック、位置引継ぎ、RAII join、credit 上限、panic 時 aborted）を一時的に無効化して対応テストが落ちることを確認し、コミットには含めない

## 実装アプローチ
1. **panic_guard の補助 API**: ワーカー側で `catch_unwind` し payload と `PanicHookInfo::location()`（または既存フックが記録した位置）を構造体で返す関数と、メイン側で位置を TLS に復元してから `resume_unwind` する関数を追加する。既存の `catch_panic` / `catch_panic_with` の挙動と位置帰属ポリシーは変えない
2. **直列パスの cancel 伝播**: renderer/encoder を scoped thread 化（または cancel を `Arc<AtomicBool>` として保持）し、各ページ処理前に `check_cancel` を見る。encoder はページ単位の協調チェックとし、処理中ページの中断はせず次ページに着手しない。メインは既存どおり `CleanCancelled` を受ける
3. **直列パスの RAII join**: channel sender/receiver と `JoinHandle` を保持するガードを作り、正常終了時は明示的に close→join、unwind 時は Drop で sender/receiver を drop して閉じたうえで join する。`std::thread::panicking()` なら join 結果の panic を再 throw せず握って二重 panic を避ける。join 結果の panic は panic_guard 補助で位置を引き継いで再 throw
4. **並列パスの credit 制御**: producer がページを dispatch する前に credit（Semaphore 相当または Mutex/Condvar カウンタ）を取得し、main が `flush_ready` で commit した分だけ返却する。credit 数は `workers + 1` 以上とし、先頭未 commit スロットが常に配送済みになるようにする。結果チャネルは bounded にするか credit と併用し、main はエラーで早期 return する場合も受信側を drop して worker の送信を unblock する
5. **並列パスの panic 捕捉と中断**: worker 本体を panic_guard 補助で包み、panic 時は `aborted` を立て、payload と位置を `Mutex<Option<...>>` に保存して break する。producer は `aborted` を見て描画を止め、main ループはチャネル終了後に保存 payload があれば位置付きで再 throw する（保存がなければ既存のエラー／件数不一致処理へ）
6. **不変条件の確認**: 直列・並列の commit・DTO・進捗呼び出し位置は変えず、credit/abort の制御だけを追加する

## 見積もり
- 2 SP（根拠: `apply.rs` の直列・並列 2 経路への cancel/RAII/credit/panic 捕捉の追加と、`panic_guard.rs` の小規模な補助 API 追加。認証や外部契約の変更はなく、正常系不変の回帰確認とテスト追加が中心）

## 技術的考慮事項
- **正常系出力・進捗順序・エラー型不変**: 出力 PDF バイト・DTO のキー/値・進捗コールバックの順序（直列は commit 順 :649-652、並列は完了順 :899-902）を変えない。エラーは既存の `CleanCancelled` / `CleanEncode` / `SuperResInference` / `PdfukeiError::Panic` のまま。`PdfukeiError::Panic` の `Display` 文言（src/error.rs:232-236）は位置を含めず、構造化フィールドのみ変わる
- **位置引継ぎの境界**: 通常の `catch_panic` は従来どおり捕捉スレッドの TLS のみを読み、他スレッドの位置を混ぜない。位置を引き継ぐのは「明示的に join したワーカーの payload を再 throw する」補助 API 経由の経路だけに限定し、既存テスト `panic_positions_never_cross_thread_boundaries` の意図と矛盾しないようにする
- **チャネル終了/join のデッドロック防止**: 直列の renderer は `sync_channel(0)`（:443-444）、encoder は `sync_channel(1)`（:476）で、main が早期 return/unwind すると送信側がブロックし得る。main 側の受信端/送信端を必ず drop（close）してから join する順序を固定する。RAII ガードの Drop では「送信端・受信端を drop → ハンドルを join」の順にする。並列は bounded 結果チャネル＋credit が互いに待ち合わないよう、main は commit 待ちで受信を止めず常に `res_rx` を drain し、credit は commit 時に返す。credit 数 >= workers + 1 をテストで固定し、早期 return 時は `res_rx` を drop して送信側のブロックを解除する
- **panic の二重伝播**: scoped thread はスコープ終了時に子の panic を自動再 throw するため、worker 内で `catch_unwind` して payload を保存する設計では子スレッドが panic で終了しない（正常終了する）ようにし、再 throw は main で 1 回だけ行う。直列 RAII join の Drop が unwinding 中に panic した場合の abort を避けるため、`std::thread::panicking()` を確認して再 throw を抑制する
- **テスト容易性**: 実ページ描画・実モデルに依存しない panic/cancel 注入手段（テスト用 `SuperResBackend` や内部関数のクロージャ注入、テスト専用フック）を用意し、重い統合テストにせず単体中心で決定的に検証する。credit 上限や in-flight 数はテストから観測できるようカウンタまたはテスト専用アクセサを置く

## 実装者向け注記
- 触る対象は `src/clean/enhance/apply.rs` と `src/panic_guard.rs` を基本とし、`src/cancel.rs`（`check_cancel` の契約）・`src/error.rs`（`Panic` の形）・公開 API は変えない
- 直列の renderer/encoder を scoped thread に変える場合、`pdf_bytes` の `Arc` や `requests` の move 構造、`:498-535` の `pipeline_outcome` と `:540-571` の `collect_outcome` の順序（collect は pipeline 成功時のみ）を崩さないこと。`:561-566` の commit 件数チェックと `:584-589` の GC も維持する
- 並列の `flush_ready`（:760-805）と main ループ（:886-933）の commit 順・進捗呼び出し位置は変えない。`aborted` は `Ordering::Relaxed` の既存慣行に合わせる
- worker panic の payload は `Box<dyn Any + Send>` を保持し、既存の `panic_payload_message`（src/panic_guard.rs:146-154）でメッセージ化できる形を保つ（外側の `catch_panic` が文言をそのまま作れるようにする）
- 既存の `with_panic_contained`（src/main.rs:326-332）や GUI の `catch_panic` 経路（gui/src-tauri/src/batch.rs:475、gui/src-tauri/src/main.rs:95-106）は変更不要。位置がフィールドに乗ることで既存の `panic_location` / GUI 表示が自動的に改善する
- 検証は `RUSTC_WRAPPER="" make ci` を必須とし、GUI 変更はないが最終ゲートで `make ci` を通す。本 PBI は `apply.rs` を共有する PBI 19・21 より先に着地させる

## Definition of Done
- [x] 全 BDD シナリオが自動テストとして実装されパスする
- [x] 受け入れ基準をすべて満たす
- [x] 既存テストの削減・緩和がないことを確認（実施前後のテスト件数を記録）
- [x] `RUSTC_WRAPPER="" make ci` 全緑（fmt / clippy `-D warnings` / JS / shell / Python / JSON / 全 Rust テスト）
- [x] ドキュメント更新済み（fix の新失敗モードは「速やかな cancel 停止・位置付き panic・credit 上限」のみで、README.md・CHANGELOG.md への反映要否を確認）
- [ ] コードレビュー完了（PR で実施）
- [x] 完了後 `pbi/archive/` へアーカイブし、ラウンド台帳のステータスを更新する（コーディネータ）

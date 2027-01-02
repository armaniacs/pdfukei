# AI 命名・2 段階フォールバック設計書

- **作成日**: 2027-01-02
- **ブランチ**: `fix/ai-naming-fallback`
- **対象**: `build.rs`, `src/ai/apple_bridge.swift`, `src/ai/apple.rs`, `src/ai/mod.rs`, `src/ai/heuristic.rs`, `gui/dist/ai_metadata.js`, `gui/dist/ocr_ai_controller.js`, `gui/dist/app.js`, `gui/dist/index.html`, `gui/dist/styles.css`, `tests/e2e/e2e_ai_metadata.rs`, `gui/tests/`, `Makefile`（`e2e-real-apple` フィルタ）

---

## 1. 背景と観測された根本原因

### 1.1 実事象

21 ページの日本語入試 PDF（`shakai-mondai.pdf`）に対し、`AIプロバイダ: 自動（オンデバイス）` でメタデータ提案を実行したところ、以下のメッセージとともに Apple Intelligence が失敗し、`heuristic`（ルールベース）へフォールバックした。

```text
フォールバック: apple_failed: AI metadata suggestion failed: Apple Intelligence inference error: Content contains 4099 tokens, which exceeds the maximum allowed context size of 4096.
```

この結果、オンデバイス AI による命名が機能していないだけでなく、フォールバック後のファイル名案の品質および GUI 上の視認性・案内にも問題が顕在化していた。

### 1.2 観測された根本原因（5 点）

1. **プロンプト固定費の二重投入**
   - `src/ai/mod.rs::build_metadata_instructions()`（約 550 文字、12 カテゴリとその説明文を含む）に加え、`src/ai/apple_bridge.swift` が `includeSchemaInPrompt: true` で `DynamicGenerationSchema`（12 カテゴリ列挙＋説明）をプロンプトへ再展開しており、本文投入前に約 1,600〜2,000 トークンを消費していた。
2. **事前トークン予算制御・出力トークン予約の不在と生 OCR テキストの一律投入**
   - `MAX_CONTEXT_CHARS = 1500` の生 OCR テキストをそのまま投入し、`GenerationOptions` にも `maximumResponseTokens` の明示予約がなく、実トークン数超過を事前回避できていなかった。
3. **SDK 世代差によるエラー捕捉漏れと単発リトライの限界**
   - `src/ai/apple_bridge.swift` は macOS 26 の `LanguageModelSession.GenerationError.exceededContextWindowSize` のみ捕捉していた。
   - macOS 27 SDK の `FoundationModels` では `LanguageModelError.contextSizeExceeded` へ移行しており（さらに GitHub Release の `.app` は macOS 26 SDK ランナーでビルドされ、利用者の macOS 27 実機で動作する）、型付き `catch` を素通りする。
   - 従来の単発固定 800 文字リトライでは再超過した場合に救済できない。
4. **事前可用性判定の不在と既定ガードレールによる誤拒否リスク**
   - 推論起動前に `SystemLanguageModel.default.availability` を確認しておらず、機能オフ・モデル準備中・非対応端末を「推論失敗」と混同し得る。
   - 既定ガードレール（`.default`）のままでは、社会科入試（歴史・法律語彙）や法務文書の変換で過剰反応・拒否を招くリスクがある。
5. **第 2 段フォールバック時の体験・品質課題**
   - `apple_failed: AI metadata suggestion failed: Apple Intelligence inference error: ...` という二重プレフィックス付きの英語エラー文字列が GUI にそのまま露出していた。
   - `#proposal-filename` が狭い 1 行 `<input>` のため、長い日本語ファイル名案が見切れて全文確認・編集がしづらかった。
   - `src/ai/heuristic.rs::strip_period_from_line` が行先頭・末尾一致しか除去せず、行中にある年度（例: `江戸川学園取手中学校 2026年度 入学試験`）が残って `2026年度_江戸川学園取手中学校 2026年度 ...` のように重複していた。

---

## 2. 設計原則（AI・デジタル改革原則との対応）

本機能はローカル端末上で動作する **Tier 1（低リスク個人向け文書整理補助）** であり、出力ファイル名の最終適用には人間の確認・承認が介在する。5 原則を以下の実装境界に落とし込む。

| 原則 | 実装レベルでの具体化 |
|---|---|
| **1. AI 前提再設計** | 決定論的前処理（ページ構造保持・ノイズ行除去・行境界切り詰め・年度重複除去）と確率的 AI（Apple Intelligence による命名・分類・要約）の責務を分離する。 |
| **2. 人間主導** | GUI 上での人間による承認・却下を維持する。フォールバック理由の原文は改ざんせず `<details>` に保持し、`--ai-provider apple` 明示時のサイレント縮退は禁止する。 |
| **3. 機動的改善** | Apple 向け指示文の文字数上限ガードをユニットテスト化し、将来のプロンプト肥大回帰を CI で検出する。`make e2e-real-apple` に長文日本語入試テキストの実機回帰 E2E を追加する。 |
| **4. 利用者起点・包摂性** | 2 段構えのグレースフルデグラデーション（1 段目: AI 内で予算制御・段階縮小再試行、2 段目: 本当に AI 不可の時だけルールベースへ縮退）を採用する。フォールバック理由は行動可能な日本語で提示し、ファイル名案は 2 行 `<textarea>` で全文確認可能にする。 |
| **5. 戦略的自律性・多元性** | `MetadataAdvisor` 抽象化と完全オフライン完結（`auto` からの自動ネットワーク通信ゼロ）を維持する。macOS 26 / 27 クロス SDK 互換を確保する。 |

---

## 3. 検討アプローチと採用判断

| 案 | 概要 | トレードオフ | 判断 |
|---|---|---|---|
| **案 A** | **トークン予算制御 ＋ 構造化コンテキスト蒸留 ＋ 2 段階フォールバック** | `build.rs` / `apple_bridge.swift` / `src/ai/` / `gui/dist/` にまたがる中規模変更になるが、原則 1 回の推論で完走し、macOS 26 / 27 双方で長期的に壊れにくい。 | **採用** |
| 案 B | 固定文字数引き下げ ＋ Swift 側文字列マッチの局所修正 | 差分は小さいが、英語・余白多めの PDF でも一律に削られて情報が落ちやすい一方、トークン密度の高い OCR 断片では初回超過→再推論の遅延が起きる。macOS 27 型付きエラーも活用できない。 | 不採用 |
| 案 C | 2 パス（冒頭・末尾を別々に要約 → 統合命名）パイプライン | 長い文脈を広く読めるが、1 ファイルあたり 2〜3 回のオンデバイス推論が走りレイテンシが悪化する。表紙・ヘッダー・奥付で決まる命名・分類・1 文要約には過剰設計。 | 不採用 |

---

## 4. 詳細設計 — 第 1 段: Apple Intelligence 完走設計

### 4.1 オンデバイス向けコンテキスト蒸留（`src/ai/heuristic.rs`, `src/ai/apple.rs`）

- 既存の `sample_context`（`MAX_CONTEXT_CHARS = 1500`）は `heuristic` / `openai-compat` 用として変更せず維持する。
- Apple Intelligence 専用の定数と蒸留関数を追加する:
  - `pub const APPLE_MAX_CONTEXT_CHARS: usize = 900;`
  - `pub fn sample_apple_context(page_texts: &[&str]) -> String`（および既存 `context: &str` 入力を蒸留する `pub fn distill_apple_context(context: &str, max_chars: usize) -> String`）。
  - `src/pipeline.rs` は変更せず、`AppleAdvisor::suggest` が `MetadataAdvisor::suggest` で受け取ったコンテキスト（`sample_context` 1,500 文字出力を含む）に対して `distill_apple_context(trimmed, APPLE_MAX_CONTEXT_CHARS)` を適用して Swift ブリッジへ渡す。`sample_apple_context` はページ配列から直接蒸留コンテキストを組み立てるヘルパー（単体テスト・直接呼び出し用）として提供する。
- 蒸留ルール:
  - ページマーカー `[ページ i/N]` と 2 ゾーン配分（6 ページ以上は冒頭 1〜3 ページに約 65%、末尾 N-1〜N ページに残り約 35%）を保持する。
  - 各ページ内から `is_noise_line` に該当する低信号行（空枠ラベル・記号列・試験注意定型文・単なるページ番号等）を優先除去し、表紙見出し・年度/日付・発行元/学校名・解答用紙ヘッダー・奥付を確実に残す。
  - **退避規則**: あるページの全行がノイズ扱いになった場合は、そのページの生テキスト（空行のみ除外）をそのまま保持して情報欠落を防ぐ。
  - 予算超過時の切り詰めは必ず**行境界**で行い、見出し単語の途中切断を防ぐ（先頭 1 行すら予算に収まらない場合のみ、その 1 行を安全に文字境界で切る）。

### 4.2 プロンプト圧縮と FFI ペイロード（`src/ai/mod.rs`, `src/ai/apple.rs`）

- `build_metadata_instructions()` は `openai_compat.rs` 用として現行のまま維持する。
- Apple Intelligence 向けに 2 段階のコンパクト指示文を追加する:
  - `pub(crate) fn build_apple_metadata_instructions() -> String`（**上限 260 文字**）:
    - 12 カテゴリ一覧とその長文説明の反復を排除し、`DynamicGenerationSchema` の `anyOf` に分類語彙を委ねる。
    - 混同しやすい分類の短い補足（例: 入試・解答用紙=`試験・評価`、問題集=`教材・学習資料`、専門/IT書=`技術書`）、表紙・奥付優先、捏造禁止、日本語命名規則（`年度または日付_発行元や学校名_文書種別や科目`、算用数字、拡張子なし、汎用名・ローマ字禁止）、1 文要約（200 字以内）のみを含める。
  - `pub(crate) fn build_apple_minimal_instructions() -> String`（**上限 100 文字**）:
    - 最終リトライ段で使う最小指示文（表紙・末尾から分類・日本語ファイル名・1 文要約を作成、捏造禁止、算用数字のみ）。
- FFI 入力 JSON ペイロード（`src/ai/apple.rs::bridge::bridge_suggest`）に `"minimal_instructions"` キーを追加する:
  ```json
  {
    "context": "...",
    "categories": ["試験・評価", "..."],
    "instructions": "...",
    "minimal_instructions": "..."
  }
  ```
  Swift 側は `"minimal_instructions"` が未指定または空文字の場合、`"instructions"` へフォールバックして後方互換を保つ。
- 生成オプションは `GenerationOptions(sampling: .greedy, maximumResponseTokens: 320)` とする。macOS 26 SDK でビルドできるよう、非推奨化された `samplingMode:` ではなく `sampling:` ラベルを維持する。

### 4.3 モデル初期化・事前可用性チェック・事前トークン予算化（`src/ai/apple_bridge.swift`）

- **モデル初期化**:
  ```swift
  let model = SystemLanguageModel(
      useCase: .general,
      guardrails: .permissiveContentTransformations
  )
  ```
  社会科入試や法務文書に対する既定ガードレールの過剰拒否を抑える。
- **事前可用性チェック**:
  推論開始前に `model.availability` を確認し、`.available` 以外なら推論を起動せず即座に構造化エラー JSON `{"code": "...", "error": "..."}` を返す:
  - `.deviceNotEligible` → `code: "device_not_eligible"`
  - `.appleIntelligenceNotEnabled` → `code: "not_enabled"`
  - `.modelNotReady` → `code: "model_not_ready"`
  - その他（将来の `@unknown default` 含む）→ `code: "unavailable"`
- **入力トークン予算式**:
  - `maximumResponseTokens = 320`
  - `systemSafetyMarginTokens = 450`
  - `inputBudget = max(512, contextSize - 320 - 450)`（4,096 トークン窓では `3,326` トークン）
- **事前調整（push-to-fit）**:
  - `#if PDFUKEI_FM_SDK_26_4` かつ `#available(macOS 26.4, *)` の場合:
    `model.contextSize` と `model.tokenCount(for:)` を用い、`Instructions(instructions)` +（`includeSchemaInPrompt` が `true` なら `schema`）+ `Prompt(context)` の合計トークン数を推論前に計測する。`inputBudget` を超える場合、合計が `inputBudget` 以下になるまで `shrinkHeadTailLines`（冒頭 65% / 末尾 35%、行境界保持、下限 80 文字）で縮小してから 1 回目の推論を実行する。
  - 上記以外（macOS 26.0〜26.3 SDK または OS）の場合:
    非 ASCII 文字比率に応じた保守的文字数予算（非 ASCII 比率 0.3 以上は上限 `750` 文字、それ未満は上限 `1,100` 文字）で `shrinkHeadTailLines` を適用してから 1 回目の推論を実行する。
  - `tokenCount(for:)` が何らかの理由で失敗した場合は、推論を止めず上記の保守的文字数予算へフォールバックする。

### 4.4 クロス SDK エラー分類と段階縮小リトライ（`src/ai/apple_bridge.swift`）

#### 3 層エラー分類 `classifyError(_ error: Error) -> ClassifiedError`

構造化種別として以下を定義する: `contextExceeded(actualTokens: Int?)`、`guardrail`、`refusal`、`rateLimited`、`timeout`、`unsupportedLocale`、`modelNotReady`、`inferenceError`。

1. **第 1 層（macOS 27 型付きマッチ）** — `#if PDFUKEI_FM_SDK_27` かつ `#available(macOS 27.0, *)`:
   - `LanguageModelError.contextSizeExceeded(let info)` → `.contextExceeded(actualTokens: info.tokenCount)`
   - `LanguageModelError.guardrailViolation` → `.guardrail`
   - `LanguageModelError.refusal` → `.refusal`
   - `LanguageModelError.rateLimited` → `.rateLimited`
   - `LanguageModelError.timeout` → `.timeout`
   - `LanguageModelError.unsupportedLanguageOrLocale` → `.unsupportedLocale`
2. **第 2 層（macOS 26 型付きマッチ）**:
   - `LanguageModelSession.GenerationError.exceededContextWindowSize` → `.contextExceeded(actualTokens: nil)`
   - `LanguageModelSession.GenerationError.guardrailViolation` → `.guardrail`
   - `LanguageModelSession.GenerationError.refusal` → `.refusal`
   - `LanguageModelSession.GenerationError.assetsUnavailable` → `.modelNotReady`
   - `LanguageModelSession.GenerationError.unsupportedLanguageOrLocale` → `.unsupportedLocale`
3. **第 3 層（クロス SDK 実行時防衛）**:
   macOS 26 SDK でビルドされたバイナリが macOS 27 ランタイム上で `LanguageModelError` を受け取った場合に備え、`String(describing: error)` と `error.localizedDescription` を結合した小文字化テキストに対して以下を判定する:
   - 超過シグナル: `exceeds the maximum allowed context size`、`contextsizeexceeded`、`exceededcontextwindowsize`、`context window` のいずれかを含む → `.contextExceeded(actualTokens: extractTokenCount(text))`（`content contains (\d+) tokens` 等の数値抽出を試みる）
   - `guardrail` → `.guardrail`
   - `refusal` → `.refusal`
   - `rate limit` / `ratelimited` → `.rateLimited`
   - `timed out` / `timeout` → `.timeout`
   - `unsupported language` / `unsupported locale` / `unsupportedlanguageorlocale` → `.unsupportedLocale`
   - 上記以外 → `.inferenceError`

#### 段階縮小リトライ（計 4 試行 = 初回 1 回 + 最大 3 回再試行）

- **リトライ対象は `.contextExceeded` のみ**。`guardrail` / `refusal` / `rateLimited` / `timeout` / `unsupportedLocale` / `modelNotReady` / `inferenceError` は待機を挟まず即終了し、対応する構造化エラー JSON を返す。
- 各試行は新しい `LanguageModelSession(model: model, instructions: activeInstructions)` を生成し、前試行の失敗履歴を一切引き継がない。
- 試行構成と縮小ルール:

| 試行 | 指示文 | `includeSchemaInPrompt` | 開始前の縮小（前回 `.contextExceeded` 時） |
|---|---|---|---|
| 初回（0） | `instructions` | `true` | 第 4.3 節の事前予算調整済みテキスト |
| 再試行 1 | `instructions` | `true` | `actualTokens` 判明時は `ratio = clamp((inputBudget / actualTokens) * 0.85, 0.25, 0.70)`、未判明時は `0.70` で `shrinkHeadTailLines`（下限 80 文字、`current.count > 80` なら最低 1 文字以上短縮） |
| 再試行 2 | `minimal_instructions` | `true` | `actualTokens` 判明時は同計算式（最大 `0.70`）、未判明時は直前比 `0.45 / 0.70`（初回比約 `0.45`）で `shrinkHeadTailLines`（下限 80 文字、同上） |
| 再試行 3（最終） | `minimal_instructions` | `false` | `actualTokens` 判明時は同計算式（最大 `0.70`）、未判明時は直前比 `0.25 / 0.45`（初回比約 `0.25`）で `shrinkHeadTailLines`（下限 80 文字、同上） |

- `includeSchemaInPrompt: false` でも `schema: schema` 引数は引き続き渡すため、FoundationModels の制約付きデコードによって 12 カテゴリ列挙と JSON 構造は維持される。
- 全 4 試行で超過が解消しない場合のみ `{"code": "context_exceeded", "error": "<最後のエラー説明>"}` を返して第 2 段フォールバックへ委譲する。

### 4.5 `build.rs` の SDK 能力検出

- `try_enable_apple_intelligence()` が解決した `FoundationModels.framework/Versions/A/Modules/FoundationModels.swiftmodule/*.swiftinterface` を読み取り、実シンボル有無で `swiftc` に定義フラグを追加する（関数 `detect_foundation_models_flags(swiftinterface_contents: &str) -> Vec<&'static str>` として単体テスト可能に分離）:
  - `func tokenCount(for ` かつ `var contextSize` を含む → `-D PDFUKEI_FM_SDK_26_4`
  - `enum LanguageModelError` を含む → `-D PDFUKEI_FM_SDK_27`
- macOS 26 CI ランナー（`PDFUKEI_REQUIRE_APPLE_INTELLIGENCE=1`）と macOS 27 ローカル環境の双方でコンパイル・リンクが通ることを保証する。
- `gui/src-tauri/build.rs` の既存リンク引数（`-Wl,-weak_framework,FoundationModels`, `-Wl,-rpath,/usr/lib/swift`）は変更しない。

---

## 5. 詳細設計 — 第 2 段: フォールバック契約・ルールベース改善・GUI 体験

### 5.1 構造化エラーコードと後方互換 `fallback_reason`（`src/ai/apple.rs`, `src/ai/mod.rs`）

- `MetadataSuggestion` の JSON フィールド構成（`suggested_filename` / `category` / `summary` / `provider_used` / `fallback_reason`、GUI 向け camelCase・CLI 向け snake_case）は変更しない。
- `src/ai/apple.rs` に内部の型付きエラー分類またはコード判定（`AppleErrorCode` / `parse_bridge_error`）を導入し、Swift ブリッジの `{"code": "...", "error": "..."}`・NULL 返却・未コンパイル・空コンテキストを以下の 13 コードへ正規化する。

| 分類プレフィックス | コード | 意味 |
|---|---|---|
| `apple_unavailable` | `not_enabled` | macOS 設定で Apple Intelligence がオフ |
| `apple_unavailable` | `model_not_ready` | モデルダウンロード・準備中（`assetsUnavailable` 含む） |
| `apple_unavailable` | `device_not_eligible` | ハードウェア非対応 |
| `apple_unavailable` | `unavailable` | その他の可用性不可（ブリッジ NULL 含む） |
| `apple_unavailable` | `not_compiled` | このバイナリに Apple Intelligence バックエンドが未組込 |
| `apple_failed` | `context_exceeded` | 段階縮小リトライ後もコンテキスト上限を超過 |
| `apple_failed` | `guardrail` | ガードレールにより生成が制限された |
| `apple_failed` | `refusal` | モデルが応答を拒否した |
| `apple_failed` | `rate_limited` | 一時的なレート制限 |
| `apple_failed` | `timeout` | 推論がタイムアウト（120 秒） |
| `apple_failed` | `unsupported_locale` | 言語またはロケール非対応 |
| `apple_failed` | `empty_context` | 文書から有効テキストを取得できなかった |
| `apple_failed` | `inference_error` | その他の推論・パースエラー |

- `fallback_reason` 文字列形式:
  - 可用性系: `apple_unavailable: [<code>] <detail>`
  - 推論失敗系: `apple_failed: [<code>] <detail>`
- `suggest_with_fallback` で `AppleAdvisor` のエラーを受け取った場合、従来の `AI metadata suggestion failed: Apple Intelligence inference error: ...` という二重プレフィックスを付けず、`apple_unavailable: [<code>] <detail>` または `apple_failed: [<code>] <detail>` をそのまま格納する。
- `AppleAdvisor::suggest` が直接返す `PdfukeiError::AiMetadata(...)` にも `Apple Intelligence` の文言を残し、既存の `e2e_explicit_apple_never_silently_falls_back` 契約（`--ai-provider apple` 明示時はエラー伝播・サイレント縮退なし）を維持する。
- `apple::tests` や `mod::tests` の汎用 `MetadataAdvisor` モックが返す素のエラー（構造化コードを持たない場合）は、従来どおり `apple_failed: <msg>` を維持する。

### 5.2 `src/ai/heuristic.rs` の局所改善

第 2 段フォールバック時に目立った破綻に絞って改善し、既存のゴールデンテスト全件を維持する。

1. **`strip_period_from_line` の行中対応**:
   - 先頭・末尾一致だけでなく、行の任意位置に出現する `period`（全角数字および漢数字和暦で同値表現される年度表記を含む）を除去する。
   - 除去後に生じる連続空白（半角・全角スペース）を単一スペースに正規化し、空になった括弧 `()` / `（）` を取り除く。
2. **`extract_cover_parts` の整形・重複排除**:
   - 各候補パーツに対して連続空白・空括弧の整形を行う。
   - 既に採用済みのパーツと同一、または正規化後に同一文字列となる重複トークン（表紙と末尾ヘッダーの二重出現など）を除外する。
3. 既存ゴールデン出力（`2023年度_〇〇学園中学校_入学試験問題（第1回）_社会`、`平成31年度_国語試問解答用紙`、`2026-12-09_Seikyu-sho`、`2026-12-09_株式会社テスト御中_請求書` 等）は一切変更しない。

### 5.3 GUI 改善（`gui/dist/`）

1. **`gui/dist/ai_metadata.js` — `formatFallbackReason(reason)` 純粋関数の追加**:
   - 戻り値: `{ summary: string, detail: string | null }`。
   - 先頭の `apple_(unavailable|failed): [<code>] ...` を解析し、既知の 13 コードを下表の日本語案内に変換し、`detail` には元の `reason` 全文をそのまま返す。

| コード | `summary`（表示文） |
|---|---|
| `not_enabled` | `Apple Intelligence がオフのため、ルールベースで作成しました（システム設定で有効化できます）` |
| `model_not_ready` | `Apple Intelligence のモデル準備中のため、ルールベースで作成しました` |
| `context_exceeded` | `文書の文字数がオンデバイス AI の上限を超えたため、ルールベースで作成しました` |
| `guardrail` / `refusal` | `オンデバイス AI が内容の自動要約を制限したため、ルールベースで作成しました` |
| `rate_limited` | `オンデバイス AI の利用制限が一時的にかかったため、ルールベースで作成しました` |
| `timeout` | `オンデバイス AI の応答がタイムアウトしたため、ルールベースで作成しました` |
| `unsupported_locale` | `オンデバイス AI がこの言語に対応していないため、ルールベースで作成しました` |
| `empty_context` | `PDF からテキストを取得できなかったため、ルールベースで作成しました（スキャン PDF は OCR をオンにしてください）` |
| `inference_error` | `オンデバイス AI の処理中にエラーが発生したため、ルールベースで作成しました` |
| `device_not_eligible` / `not_compiled` / `unavailable` | `この環境では Apple Intelligence が利用できないため、ルールベースで作成しました` |

   - 未知フォーマットの文字列（例: 既存テストの `"fallback"`）が渡された場合は `{ summary: "フォールバック: <raw>", detail: null }` を返し、後方互換を維持する。
   - あわせて改行除去ヘルパー `normalizeFilenameInput(value)`（`\r` / `\n` を除去し前後空白をトリム）を提供する。
2. **`gui/dist/index.html` / `gui/dist/styles.css` / `gui/dist/ocr_ai_controller.js` / `gui/dist/app.js`**:
   - `#proposal-fallback` を `<div id="proposal-fallback" class="proposal-fallback" hidden>` にし、その中に要約テキスト用要素（`#proposal-fallback-summary`）と折りたたみ詳細 `<details id="proposal-fallback-details" class="proposal-fallback-details" hidden>`（`<summary>詳細</summary><pre id="proposal-fallback-raw"></pre>`）を配置する（ただしテスト用スタブ等でサブ要素がない場合は `#proposal-fallback.textContent` へ直接要約を入れる後方互換フォールバックを保つ）。
   - `#proposal-filename` を 1 行 `<input type="text">` から `<textarea id="proposal-filename" class="text-input proposal-filename-input" rows="2" autocomplete="off" spellcheck="false"></textarea>` へ変更する。
   - 表示設定時・入力時・承認時に `normalizeFilenameInput` で改行を除去し、`title` 属性へ全文を同期する。スタイルは `resize: vertical; word-break: break-all;` 等で狭いサイドバー幅でも読みやすくする。

---

## 6. スコープ外（明示的非ゴール）

- `auto` プロバイダから `openai-compat` への自動ネットワークフォールバックは行わない（プライバシー・ゼロネットワーク既定の原則を維持）。
- 2 パス分割要約（マップ・リデュース）は導入しない。
- `MetadataSuggestion` の JSON キー変更や破壊的変更は行わない。
- `heuristic` / `openai-compat` 用の `sample_context`（上限 1,500 文字）および `build_metadata_instructions()` の仕様変更は行わない。

---

## 7. 検証・回帰テスト計画

1. **Rust ユニットテスト**:
   - `sample_apple_context` / `distill_apple_context`: ノイズ行優先除去、冒頭・末尾 65:35 配分、行境界切り詰め、全ノイズページの生テキスト退避、`APPLE_MAX_CONTEXT_CHARS` 上限順守。
   - プロンプト長ガード: `build_apple_metadata_instructions().chars().count() <= 260`、`build_apple_minimal_instructions().chars().count() <= 100`。
   - 構造化エラーコード分類: 全 13 コードが `apple_unavailable: [<code>]` / `apple_failed: [<code>]` のどちらに分類されるか、二重プレフィックス（`AI metadata suggestion failed: Apple Intelligence inference error:`）が含まれないこと、未コード化エラーは従来の `apple_failed:` を維持すること。
   - `heuristic.rs`: 行中の年度重複除去（例: `江戸川学園取手中学校 2026年度 入学試験問題` + `period = "2026年度"`）、空括弧・連続空白の整形、重複トークン除外、既存ゴールデン全件パス。
   - `build.rs`: `detect_foundation_models_flags` が macOS 26.0 / 26.4 / 27.0 相当の `.swiftinterface` 断片から正しい `-D` フラグを返すこと。
2. **GUI JS テスト（`gui/tests/`）**:
   - `ai_metadata.test.mjs`: `formatFallbackReason` の全 13 コードと未知文字列、および `normalizeFilenameInput` の改行除去。
   - `ocr_ai_controller.test.mjs`: 構造化コード時の要約＋折りたたみ原文表示、未知文字列 `"fallback"` の後方互換、`proposalFilename` の `title` 同期。
3. **実機 Apple Intelligence 回帰 E2E（`tests/e2e/e2e_ai_metadata.rs` / `Makefile` `e2e-real-apple`）**:
   - `PDFUKEI_TEST_REAL_APPLE=1` でのみ実行される回帰テストを追加する。
   - `tests/e2e/e2e_ai_metadata.rs` に UTF-16BE BOM 付きマルチページ日本語 PDF 生成ヘルパーを追加して 2,500〜4,000 文字級の日本語入試問題テキスト（表紙＋長文設問＋解答用紙ヘッダー）を入力 PDF へ埋め込み、`--suggest-metadata --ai-provider auto --dry-run --format json` を実行して `provider_used == "apple"`・`fallback_reason == null`・`category == "試験・評価"` で完走することを実機検証する。
   - `Makefile` の `e2e-real-apple` フィルタを既存の `e2e_explicit_apple_never_silently_falls_back` に加えて上記回帰テストも実行する形へ更新する。
4. **全体検証**:
   - `make ci` 全パス（fmt / clippy `-D warnings` / JS・Python・shell・JSON 検査 / 全 Rust ユニット・統合・ガード・CLI E2E・GUI バックエンドテスト）。
   - `.app` 構成や GUI 連携確認として必要に応じ `make e2e-app` を実行する。

# 学習ベース文書復元・超解像 Phase 1 早期棄却ゲート結果（PBI-16）

実施日: 2026-12-20
対象 PBI: [2026-12-20-16-backlog-learned-document-restoration.md](archive/2026-12-20-16-backlog-learned-document-restoration.md)
前提: [PBI-18/15 古典的ぼけ改善結果](2026-12-20-18-enhance-text-classical-spike-results.md) / [PBI-17 OCR 可読化スパイク結果](2026-12-20-17-ocr-document-readability-spike-results.md)
関連: [ぼやけスキャン可読化 台帳](2026-12-20-00-backlog-blurry-scan-readability.md) / [設計書 5章](../docs/superpowers/specs/2026-12-20-blurry-scan-readability-design.md)

## 結論（no-go）

**判定: no-go（Phase 1 早期棄却ゲートで全候補が不通過）**

- 複数候補を調査したが、**モデル重みと学習データの双方について商用利用・再配布可能なライセンスが明確な候補が 0 件**だった。
- 唯一、学習データのライセンスが明確だった NAFNet も、**上流の事前学習重みのライセンスが未明示**（著作者への確認 issue が未回答）でライセンスゲートに不通過。さらに公開変換 ONNX を `tract-onnx 0.23.11` で実測したところ、**固定 256×256 入力・単一ストリームで約 0.30 秒/タイル**、A4 150 DPI 換算で概算 10.5 秒/頁となり、**2〜3 秒/頁**の CPU 速度上限も超過した。
- ゲート規則（1 つでも未達なら Phase 2 精度評価へ進まず即 no-go）に従い、**CER/WER・字形トポロジー・ハルシネーション率の Phase 2 評価は実施しない**。
- 本 PBI は評価スパイクのため、**製品コード（`src/`・`gui/`・`Cargo.toml`・`tests/`）は変更していない**。モデル重み・評価画像・外部過去問データもリポジトリへ持ち込んでいない。
- 将来、上流重みの書面での商用・再配布許諾や、強ぼけ残課題に対する権利明確・軽量・`tract-onnx` 互換の新候補が出た場合のみ再検討する。

---

## 1. 評価開始前に固定した設計

Phase 2 は実施しなかったが、将来の再評価で都合よく基準を変えないよう、評価条件と指標を先に固定した。

### 1.1 評価データ（合成・自前生成のみ）

- 権利明確な合成ページ（縦書き・横書き、画数の多い漢字、濁点、句読点、ルビ、写真/図版混在）を用いる。
- 150〜300 DPI 相当を想定し、決定論的に次の劣化を付与する: 軽いぼけ（ガウスぼけ・軽い運動ぼけ）、退色、照明ムラ、ガウスノイズ、JPEG 圧縮（Q85 前後）、軽い傾き。
- 外部の過去問 PDF・抽出画像・問題文・個人情報は使用しない。

### 1.2 指標

- OCR CER / WER（PBI-15 ベースライン比）と読み順
- CJK 画数・カウンタ（「口」「田」「日」）・濁点・句読点・ルビのトポロジー保持
- 誤字形（ハルシネーション）率と、高信頼度で誤字を生成しないこと
- 保護指標: 写真・薄灰色図版・高輝度黄色図版の平均輝度/彩度、暖色紙・白紙の裏写り、赤色相
- 原則として PSNR/SSIM は補助指標に留め、単独で採用判定しない

### 1.3 Phase 1 早期棄却ゲート（本結果で適用）

1. **ライセンス・学習データ権利**: モデル重みと学習データの双方が Apache-2.0 / MIT / BSD / CC BY 4.0 等の商用利用・再配布可能なライセンスであること。CC-BY-NC・研究専用・権利不明・書面許諾未確認は即 no-go。
2. **`tract-onnx` 互換性**: `ort` / `onnxruntime` 等のネイティブランタイムを追加せず、既存の純 Rust `tract-onnx 0.23.11` でロード・CPU 推論できること。
3. **`--release` CPU 速度・メモリ上限**: 150 DPI 片面あたり目安 **2〜3 秒/頁以内**、実用メモリ内に収まること（本ゲートでは速度・メモリの両方を確認対象とする）。
4. いずれか 1 つでも未達なら、Phase 2 の精度評価へ進まず即 no-go とし、製品変更を行わない。

---

## 2. 候補調査一覧（Phase 1）

| 候補 | 用途・方式 | コード/重みのライセンス | 学習データとライセンス | 配布形式・サイズ | `tract-onnx 0.23.11` | CPU 速度（150 DPI 目安） | Phase 1 判定 |
|---|---|---|---|---|---|---|---|
| **NAFNet**（GoPro / REDS / SIDD） | 自然画像の非線形活性なし CNN 復元（デブラー・JPEG ノイズ除去・デノイズ） | コード MIT。**事前学習重みの商用/再配布ライセンスは未明示**（公式 issue #194 未回答） | GoPro: CC BY 4.0 / REDS: CC BY 4.0 / SIDD: MIT | 公式 `.pth` は Google Drive 配布（community ONNX 変換あり） | **可**（公開変換 width32 ONNX でロード・最適化・推論成功） | **不通過**: 実測 0.301 秒/256×256 タイル、A4 概算 10.5 秒/頁（単一ストリーム、重なり込みでさらに増） | **no-go**（重みライセンス不明＋速度超過） |
| **Real-ESRGAN**（x4plus / general x4v3 等） | 汎用画像 SR / 復元 GAN | BSD-3-Clause（コード・配布物） | DF2K（DIV2K + Flickr2K）+ OST。**DIV2K は学術研究目的限定**、Flickr2K/OST の商用権利も不明 | 公式 `.pth` / NCNN 配布 | 未検証（ライセンスゲートで失格） | 未計測（同上） | **no-go**（学習データ権利不通過） |
| **SwinIR**（classical / real SR / denoise / JPEG CAR） | Swin Transformer ベース画像復元 | Apache-2.0（コード・HF 公開重みカード） | DIV2K / DF2K / DFWB / BSRGAN 系。**DIV2K は学術研究目的限定**、その他データセットの商用許諾も不明 | 公式 `.pth` | 未検証（ライセンスゲートで失格） | 未計測（同上） | **no-go**（学習データ権利不通過） |
| **DocDiff** | 文書特化の残差拡散モデル（文書デブラー・デノイズ・二値化・透かし/印影除去） | リポジトリ MIT（重みは `checksave/` 配布） | 文書ぼけ学習に Hradiš et al. BMVC 2015 のデータセットと内部背景画像を使用と記載。**商用・再配布ライセンスが未明示**、内部画像は非公開 | 公式 PyTorch 重み（約 4.17M params、100 ステップ拡散） | 未検証（ライセンスゲートで失格） | 未計測（同上。100 ステップ拡散で上限超過が強く懸念される） | **no-go**（学習データ権利不明） |
| **DE-GAN** | 文書二値化・デブラー・透かし除去 GAN | **学術研究専用**（README に「commercial use は著者へ連絡」と明記） | DIBCO 系データベース | 公式実装の重み | 未検証（ライセンスゲートで失格） | 未計測（同上） | **no-go**（重みが研究専用） |

補足: 一般的な軽量 SR モデル（ESPCN / FSRCNN / EDSR 等の OpenCV dnn_superres 系）は、DIV2K・BSDS 等の研究/権利不明瞭データを学習元とするものが多く、文書ぼけ復元への特化もないため、Phase 1 の候補を通過させる根拠にならない。必要であれば将来の再評価で別途ライセンス確認する。

---

## 3. 候補ごとの根拠

### 3.1 NAFNet（唯一、学習データと tract 動作まで確認できた候補）

- 根拠 URL:
  - コード/ライセンス: <https://github.com/megvii-research/NAFNet> / <https://github.com/megvii-research/NAFNet/blob/main/LICENSE>（MIT）
  - 事前学習重み一覧（Google Drive 配布）: <https://github.com/megvii-research/NAFNet#results-and-pre-trained-models>
  - 重みライセンス確認 issue #194（open・コメント 0）: <https://github.com/megvii-research/NAFNet/issues/194>
  - SIDD ライセンス（MIT）: <https://abdokamel.github.io/sidd/>
  - GoPro ライセンス（CC BY 4.0）: <https://seungjunnah.github.io/Datasets/gopro.html>
  - REDS ライセンス（CC BY 4.0）: <https://seungjunnah.github.io/Datasets/reds.html>
- **ライセンスゲート不通過**: 学習データ（GoPro / REDS / SIDD）は商用・再配布可能なライセンスだが、公式の事前学習重みは Google Drive 配布で、リポジトリ LICENSE が重みにも及ぶか、商用利用・再配布が可能かが明示されていない。issue #194 は同じ論点を質問しているが回答がない。ゲート規則の「権利不明・書面許諾未確認は即 no-go」に該当する。
- **tract-onnx / 速度の参考実測**（ライセンス不通過のため Phase 2 は未実施）:
  - 使用した公開変換 ONNX: `mlboydaisuke/NAFNet-GoPro-width32-OpenVINO` の `nafnet_fp16.onnx`（<https://huggingface.co/mlboydaisuke/NAFNet-GoPro-width32-OpenVINO>、カード上 MIT、75,757,684 bytes、SHA-256 `9e3e1699ffddf39a17a9572ef7da7030da6b96827f681b60e59c041a5523d6e3`）。上流は `litert-community/NAFNet-GoPro-width32-LiteRT` 由来。変換モデル自体のライセンス表記は上流重みの書面許諾ではない。
  - グラフ: opset 17、入力固定 `[1, 3, 256, 256]`、出力 `[1, 3, 256, 256]`、2,503 ノード。演算子は `Mul` / `Transpose` / `Reshape` / `Conv` / `Add` / `ReduceSum` / `Slice` / `Sub` / `Sqrt` / `Reciprocal` / `Resize` / `Pad` のみで、`tract-onnx 0.23.11` の登録演算子で処理できた。
  - 計測環境: Apple M1（8 コア、16 GB RAM）、`--release` のリポジトリ外スクラッチ Rust ハーネス、`tract-onnx = "=0.23.11"`、入力は `0.5` 一様の `1×3×256×256` f32。
  - 実測: モデルロード 178.9 ms、`into_optimized` 2.194 s、`into_runnable` 2.44 ms、初回推論 308.3 ms、連続 3 回 300.9 / 307.5 / 301.4 ms。出力形状は期待どおり `[1, 3, 256, 256]`。
  - A4 150 DPI 相当（約 1240×1754 px）を重なりなし 256×256 タイルに分割すると 5×7 = 35 タイル必要で、単純計算 **約 10.5 秒/頁**（タイル境界の重なり・パディング・前後処理は含まず、単一実行ストリーム）。2〜3 秒/頁の上限を大きく超える。メモリは速度超過とライセンス不明のため本格計測を打ち切った。
- 結論: 仮に重みライセンスが書面で MIT と確認されても、少なくともこの公開変換モデルの構成では CPU 速度ゲートも不通過。他形式（公式 PyTorch/動的 ONNX 変換）での再挑戦は、重みライセンス明確化と速度改善の両方が前提。

### 3.2 Real-ESRGAN

- 根拠 URL:
  - ライセンス（BSD-3-Clause）: <https://github.com/xinntao/Real-ESRGAN/blob/master/LICENSE>
  - 学習データ（DF2K = DIV2K + Flickr2K、OST）: <https://github.com/xinntao/Real-ESRGAN/blob/master/docs/Training.md>
  - DIV2K 公式の利用条件（「made available for academic research purpose only」、画像の著作権は元権利者）: <https://data.vision.ee.ethz.ch/cvl/DIV2K/>
  - 商用利用・学習データについての未回答 issue #1015: <https://github.com/xinntao/Real-ESRGAN/issues/1015>
- **学習データ権利ゲート不通過**: DIV2K が学術研究目的限定で、重みは商用可能そうに見えても学習データ側の商用利用・再配布許諾が確認できない。Flickr2K・OST も同様に商用条件が不明。汎用写真向け GAN で CJK 字形ハルシネーションリスクも高く、Phase 2 へ進めない。
- tract/CPU はゲート後段のため未検証。

### 3.3 SwinIR

- 根拠 URL:
  - ライセンス（Apache-2.0）: <https://github.com/JingyunLiang/SwinIR/blob/main/LICENSE>
  - 公式 README（学習データに DIV2K / DF2K、実世界 SR は BSRGAN 系）: <https://github.com/JingyunLiang/SwinIR>
  - HF 重みカード（Apache-2.0 表記）: <https://huggingface.co/deepinv/swinir>
- **学習データ権利ゲート不通過**: 複数の公式モデルが DIV2K を学習元にしており、DIV2K の学術研究目的限定条件に抵触する。DF2K（Flickr2K）や実世界 SR の劣化合成元データについても商用・再配布許諾が明示されていない。
- Transformer 系のため ONNX 変換・演算子対応確認も必要だが、ライセンスゲートで失格したため未検証。

### 3.4 DocDiff

- 根拠 URL:
  - リポジトリ（MIT）: <https://github.com/Royalvice/DocDiff>
  - 公式 README（学習データ・推論設定）: <https://github.com/Royalvice/DocDiff/blob/main/README.EN.md>
  - 論文: <https://arxiv.org/abs/2305.03892>
- **学習データ権利ゲート不通過**: 文書デブラー学習に Hradiš et al. BMVC 2015 の文書データセットを用い、背景画像の一部は内部データで非公開とされている。学習データの商用利用・再配布ライセンスが明示されていない。
- 推論は 100 ステップの決定論的拡散（DDIM 系）で、CPU で 2〜3 秒/頁に収まる見込みが低いが、ライセンスゲートで失格したため速度計測は行わない。

### 3.5 DE-GAN

- 根拠 URL:
  - 公式リポジトリ: <https://github.com/dali92002/DE-GAN>（README に「This work is only allowed for academic research use. For commercial use, please contact the author.」）
  - 論文: <https://arxiv.org/abs/2010.08764>
- **重み・コードのライセンスゲート不通過**: 明示的に学術研究専用で、商用利用・再配布には著者連絡が必要。その他のゲートは評価せず即 no-go。

---

## 4. Phase 2・リポジトリ衛生・再現手順

- **Phase 2 精度評価**: Phase 1 通過候補が 0 件のため **N/A（未実施）**。CER/WER・トポロジー・ハルシネーション率・保護指標の数値は本結果に含めない。
- **リポジトリ衛生**:
  - モデル重み・ONNX ファイル・外部評価画像・過去問 PDF・個人情報はリポジトリへ追加していない。
  - NAFNet の調査用ダウンロードと `tract-onnx` ハーネスはリポジトリ外の一時ディレクトリのみで使用し、リポジトリ・コミットには含めない。
  - 製品コード（`src/`・`gui/`・`Cargo.toml`・`tests/`）は変更していない。
- **既存ガード**: `RUSTC_WRAPPER="" make ci` を実行し全緑（本 PBI は文書のみの変更）。
- **再現手順（概要）**:
  1. 上記各公式URLで LICENSE・学習データ・重み配布ページを確認する。
  2. NAFNet の公開 ONNX をリポジトリ外へ取得し、SHA-256 とファイルサイズを確認する。
  3. `tract-onnx = "=0.23.11"` の最小 Rust ハーネスでモデルをロードし、`into_optimized` → `into_runnable` → `[1,3,256,256]` f32 入力で推論時間を計測する。
  4. 推論結果の演算子・入力固定形状と、A4 150 DPI のタイル数から頁あたり時間を概算する。
  5. ライセンスゲートの未達理由と合わせて no-go を記録する。

---

## 5. 引き継ぎ（将来の再検討条件）

次のいずれかを満たす新情報が出るまで、学習ベース復元・超解像は **no-go を維持** し、製品へのオプション追加・モデル配布・依存追加を行わない。

- モデル重みと学習データの双方について、商用利用・再配布を明示した書面または明確なライセンスが確認できる（例: NAFNet 上流重みの著作者回答）。
- 文書向け復元/超解像で、`tract-onnx 0.23.11` の既存演算子のみ・動的または 150 DPI 全ページ入力で **2〜3 秒/頁以内**（CPU、オフライン、実用メモリ）を満たす候補が現れる。
- 強ぼけ・低解像度の残課題が、既存の `--enhance-text` / `--ocr` / `--ocr-sidecar` では解決できないと新しい評価で定量化された場合。

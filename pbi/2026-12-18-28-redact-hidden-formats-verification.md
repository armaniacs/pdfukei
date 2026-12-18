# 技術検証メモ: `--redact-hidden` 追加画像形式・色空間（2026-12-18）

対象 PBI: `pbi/2026-12-18-28-feat-redact-hidden-additional-formats.md`（PBI-28）
前提: 純 Rust・外部 PDF ライブラリ禁止・JPEG 境界ブロック再エンコード以外の非可逆再エンコード禁止（`tests/architecture_guard.rs`）。

## 現状確認

- `src/redact/raster.rs` の generic path は `/ColorSpace` から成分数を解決し（Gray=1 / RGB=3 / CMYK=4 / Indexed=1 / ICCBased=N 等）、`BitsPerComponent` は 1/2/4/8/16 に対応してバイト単位の可逆 crop・blanking を行う。
- `src/redact/ccitt.rs` は `fax` クレートで CCITT G4（DecodeParms `/K < 0`）のみをデコードし、`/K >= 0`（G3）は明示エラーにしている。
- `src/redact/jpeg.rs` は `dct-io` で baseline（SOF0/SOF1）を係数操作し、SOF2 等の progressive/lossless/arithmetic は明示エラーにしている。
- `src/redact/raster.rs` の `image_kind` は `Flate` 系・`CCITTFaxDecode`・`DCTDecode` 以外の単一フィルタ（`JPXDecode` / `JBIG2Decode` 等）を理由付きで拒否する。複合フィルタチェーンも拒否する。

## 形式別の裁定

| 形式・色空間 | 現状 | 裁定 | 根拠・テスト |
|---|---|---|---|
| Generic（Flate/LZW/RunLength/ASCII85/ASCIIHex/非圧縮）+ Gray/RGB/CMYK/Indexed/ICCBased、1/2/4/8/16bit | 既存実装で可逆 crop 可能 | **対応を維持・テストで固定** | 16bit は big-endian サンプル単位で保持。CMYK 4成分・Indexed の可視側画素一致と隠れ側除去を `tests/redact_hidden_slice3.rs` で確認 |
| JPEG baseline Gray/RGB | 既存実装で係数操作可 | **対応を維持** | 既存 `tests/redact_hidden.rs` の JPEG テストを維持 |
| JPEG progressive（SOF2 等） | `jpeg.rs` が明示エラー | **非対応（fail-closed）** | `dct-io` は baseline 係数操作前提。progressive を非可逆再エンコードで処理する方針は未承認のため拒否。`redact_hidden_slice3.rs` で page 1 + progressive のエラーを固定 |
| JPEG CMYK（4コンポーネント baseline） | components 数チェックを追加し明示エラー化 | **非対応（fail-closed）** | 現有依存に CMYK JPEG の係数再エンコード検証実績と合成フィクスチャがない。黙って成功させず「CMYK/4-component JPEG is not supported」で拒否するテストを追加 |
| JPEG 2000（JPXDecode） | `image_kind` が unsupported filter で拒否 | **非対応（fail-closed）** | 純 Rust の JPEG 2000 デコーダ/エンコーダ候補はあるが、再符号化の可逆性・ライセンス・MSRV・バイナリサイズの検証が必要で、今回の 5 SP では採用しない（既存 `tests/redact_hidden.rs` と `slice3` で明示エラーを固定） |
| JBIG2（JBIG2Decode） | `image_kind` が unsupported filter で拒否 | **非対応（fail-closed）** | 純 Rust JBIG2 実装は現有依存になく、外部バイナリ・lib 禁止のため新規導入しない。明示エラーを `slice3` で固定 |
| CCITT G3（K >= 0） | `ccitt.rs` が明示エラー | **非対応（fail-closed）** | 現有 `fax` 利用は G4 デコード経路のみ。G3 は別デコーダ検証が必要なため拒否を固定 |

## MSRV・依存への影響

- 新規クレート・外部バイナリ・外部 PDF ライブラリの追加は **なし**。
- Cargo MSRV（Rust 1.85 以降）の変更は **なし**。
- JPEG 2000 / JBIG2 を将来対応する場合は、別途技術スパイク PBI を起票し、候補クレートのライセンス・MSRV・純 Rust 性・可逆性を検証してから採否を決める（再検討トリガー）。

## 追加テスト

`tests/redact_hidden_slice3.rs`:
- generic CMYK 8bit の可視側画素一致・隠れ側除去
- generic 16bit Gray の big-endian サンプル保持・Indexed の index 保持
- progressive JPEG / 4コンポーネント JPEG の理由付き fail-closed
- JBIG2 / JPX / CCITT G3 の理由付き fail-closed

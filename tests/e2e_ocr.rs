//! End-to-end CLI tests for PBI-08: on-device Japanese OCR extraction (`--ocr`).
//!
//! Uses tiny valid ONNX graphs (`det` + `rec` with Japanese dictionary entries
//! in `inference.yml`) built in-memory so the real `pure-onnx-ocr` (`tract-onnx`)
//! + `hayro` rasterization pipeline executes hermetically with zero network access.

use std::path::{Path, PathBuf};
use std::process::Command;

use lopdf::content::{Content, Operation};
use lopdf::{Document, Object, Stream, dictionary};

fn pdfukei_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_pdfukei"))
}

// --- Minimal ONNX Protobuf Builder (opset 11, ir_version 7) ---

fn pb_varint(mut v: u64, out: &mut Vec<u8>) {
    loop {
        let mut b = (v & 0x7f) as u8;
        v >>= 7;
        if v != 0 {
            b |= 0x80;
        }
        out.push(b);
        if v == 0 {
            break;
        }
    }
}

fn pb_tag(field: u32, wire: u8, out: &mut Vec<u8>) {
    pb_varint(((field as u64) << 3) | (wire as u64), out);
}

fn pb_int64(field: u32, val: i64, out: &mut Vec<u8>) {
    pb_tag(field, 0, out);
    pb_varint(val as u64, out);
}

fn pb_bytes(field: u32, data: &[u8], out: &mut Vec<u8>) {
    pb_tag(field, 2, out);
    pb_varint(data.len() as u64, out);
    out.extend_from_slice(data);
}

fn pb_str(field: u32, s: &str, out: &mut Vec<u8>) {
    pb_bytes(field, s.as_bytes(), out);
}

fn onnx_dim_param(param: &str) -> Vec<u8> {
    let mut d = Vec::new();
    pb_str(2, param, &mut d); // Dimension.dim_param = 2
    d
}

fn onnx_dim_value(val: i64) -> Vec<u8> {
    let mut d = Vec::new();
    pb_int64(1, val, &mut d); // Dimension.dim_value = 1
    d
}

fn onnx_value_info_f32(name: &str, dims: &[Vec<u8>]) -> Vec<u8> {
    // TensorShapeProto: dim = 1
    let mut shape = Vec::new();
    for d in dims {
        pb_bytes(1, d, &mut shape);
    }
    // TypeProto.Tensor: elem_type = 1 (FLOAT = 1), shape = 2
    let mut tensor_ty = Vec::new();
    pb_int64(1, 1, &mut tensor_ty);
    pb_bytes(2, &shape, &mut tensor_ty);
    // TypeProto: tensor_type = 1
    let mut ty = Vec::new();
    pb_bytes(1, &tensor_ty, &mut ty);
    // ValueInfoProto: name = 1, type = 2
    let mut vi = Vec::new();
    pb_str(1, name, &mut vi);
    pb_bytes(2, &ty, &mut vi);
    vi
}

fn onnx_attr_ints(name: &str, ints: &[i64]) -> Vec<u8> {
    // AttributeProto: name = 1, ints = 8, type = 20 (INTS = 7)
    let mut a = Vec::new();
    pb_str(1, name, &mut a);
    for &v in ints {
        pb_int64(8, v, &mut a);
    }
    pb_int64(20, 7, &mut a);
    a
}

fn onnx_attr_int(name: &str, val: i64) -> Vec<u8> {
    // AttributeProto: name = 1, i = 3, type = 20 (INT = 2)
    let mut a = Vec::new();
    pb_str(1, name, &mut a);
    pb_int64(3, val, &mut a);
    pb_int64(20, 2, &mut a);
    a
}

fn onnx_node(op_type: &str, inputs: &[&str], outputs: &[&str], attrs: &[Vec<u8>]) -> Vec<u8> {
    // NodeProto: input = 1, output = 2, name = 3, op_type = 4, attribute = 5
    let mut n = Vec::new();
    for i in inputs {
        pb_str(1, i, &mut n);
    }
    for o in outputs {
        pb_str(2, o, &mut n);
    }
    pb_str(4, op_type, &mut n);
    for a in attrs {
        pb_bytes(5, a, &mut n);
    }
    n
}

fn onnx_tensor_f32(name: &str, dims: &[i64], values: &[f32]) -> Vec<u8> {
    // TensorProto: dims = 1, data_type = 2 (FLOAT = 1), name = 8, raw_data = 9
    let mut t = Vec::new();
    for &d in dims {
        pb_int64(1, d, &mut t);
    }
    pb_int64(2, 1, &mut t);
    pb_str(8, name, &mut t);
    let mut raw = Vec::with_capacity(values.len() * 4);
    for &v in values {
        raw.extend_from_slice(&v.to_le_bytes());
    }
    pb_bytes(9, &raw, &mut t);
    t
}

fn onnx_model(
    graph_name: &str,
    inputs: &[Vec<u8>],
    outputs: &[Vec<u8>],
    initializers: &[Vec<u8>],
    nodes: &[Vec<u8>],
) -> Vec<u8> {
    // GraphProto: node = 1, name = 2, initializer = 5, input = 11, output = 12
    let mut g = Vec::new();
    for n in nodes {
        pb_bytes(1, n, &mut g);
    }
    pb_str(2, graph_name, &mut g);
    for init in initializers {
        pb_bytes(5, init, &mut g);
    }
    for i in inputs {
        pb_bytes(11, i, &mut g);
    }
    for o in outputs {
        pb_bytes(12, o, &mut g);
    }
    // OperatorSetIdProto: domain = 1 (""), version = 2 (11)
    let mut opset = Vec::new();
    pb_str(1, "", &mut opset);
    pb_int64(2, 11, &mut opset);

    // ModelProto: ir_version = 1 (7), graph = 7, opset_import = 8
    let mut m = Vec::new();
    pb_int64(1, 7, &mut m);
    pb_bytes(7, &g, &mut m);
    pb_bytes(8, &opset, &mut m);
    m
}

/// Build a tiny DBNet-compatible detection ONNX model:
/// `x: [1, 3, H, W] -> ReduceMean(axes=[1], keepdims=1) -> Neg -> Sigmoid -> y: [1, 1, H, W]`.
/// White normalized pixels (~+2.2) map to ~0.10 (< thresh 0.3);
/// dark ink pixels (~-1.9) map to ~0.87 (> box_thresh 0.5).
fn build_synthetic_det_onnx() -> Vec<u8> {
    let input = onnx_value_info_f32(
        "x",
        &[
            onnx_dim_value(1),
            onnx_dim_value(3),
            onnx_dim_param("height"),
            onnx_dim_param("width"),
        ],
    );
    let output = onnx_value_info_f32(
        "y",
        &[
            onnx_dim_value(1),
            onnx_dim_value(1),
            onnx_dim_param("height"),
            onnx_dim_param("width"),
        ],
    );
    let nodes = vec![
        onnx_node(
            "ReduceMean",
            &["x"],
            &["mean_c"],
            &[onnx_attr_ints("axes", &[1]), onnx_attr_int("keepdims", 1)],
        ),
        onnx_node("Neg", &["mean_c"], &["neg_c"], &[]),
        onnx_node("Sigmoid", &["neg_c"], &["y"], &[]),
    ];
    onnx_model("synthetic_det", &[input], &[output], &[], &nodes)
}

/// Build a tiny CTC recognition ONNX model:
/// `x: [batch, 3, 48, width] -> Conv(5x[3,48,8], stride=[48,8]) -> Squeeze([2]) -> Transpose([0,2,1]) -> Softmax(axis=2) -> y: [batch, time, 5]`.
///
/// Weights sample the vertical center band (`y = 18..30`) of each 48px-high crop so unclip white
/// margins at the top/bottom do not dilute the stroke intensity:
/// - High-contrast dark ink (`g = 0.02`, normalized `-0.96`) yields softmax confidence ~`0.77` (`>= 0.5`) for `"日"`.
/// - Faint smudge noise (`g = 0.26`, normalized `-0.48`) yields softmax confidence ~`0.30` (`< 0.5`) and is filtered out!
fn build_synthetic_rec_onnx() -> Vec<u8> {
    let input = onnx_value_info_f32(
        "x",
        &[
            onnx_dim_param("batch"),
            onnx_dim_value(3),
            onnx_dim_value(48),
            onnx_dim_param("width"),
        ],
    );
    let output = onnx_value_info_f32(
        "y",
        &[
            onnx_dim_param("batch"),
            onnx_dim_param("time"),
            onnx_dim_value(5),
        ],
    );
    // 5 classes: 0 = CTC blank, 1 = "日", 2 = "本", 3 = "語", 4 = " " (use_space_char).
    // Kernel shape: [5, 3, 48, 8].
    let kernel_elems_per_out = 3 * 48 * 8;
    let mut weights = vec![0.0f32; 5 * kernel_elems_per_out];
    let class1_base = kernel_elems_per_out;
    for c in 0..3 {
        for y in 18..30 {
            for x in 0..8 {
                let idx = class1_base + c * (48 * 8) + y * 8 + x;
                weights[idx] = -0.015;
            }
        }
    }
    // Note: when RecResizeImg right-pads a short crop to width=320 with white (+1.0),
    // white right-padding columns have `w*x = 288 * (+1.0) * (-0.015) = -4.32`, so class 1 logit
    // drops to `-5.52` on right-padding while CTC blank (class 0, bias 0.7) wins on padding!
    // Wait: make sure CTC blank (class 0) wins on white right-padding (`+1.0`) so padding doesn't
    // emit extra non-Japanese tokens! With `bias = [0.7, -1.2, 0.4, 0.4, 0.4]`:
    // - On white padding (`px = +1.0`): class 0 logit = `0.7` > `0.4` -> emits CTC blank (ignored!).
    // - On dark ink (`px = -0.96`): class 1 logit = `4.15 - 1.2 = 2.95` -> softmax prob = `19.1 / (19.1 + 2.01 + 3*1.49) = 0.75` (>= 0.5, emits `"日"`!).
    // - On faint smudge (`px = -0.48`): class 1 logit = `2.07 - 1.2 = 0.87` -> softmax prob = `2.39 / (2.39 + 2.01 + 3*1.49) = 0.27` (< 0.5, filtered out!).
    let bias = vec![0.7f32, -1.2, 0.4, 0.4, 0.4];

    let initializers = vec![
        onnx_tensor_f32("conv_w", &[5, 3, 48, 8], &weights),
        onnx_tensor_f32("conv_b", &[5], &bias),
    ];
    let nodes = vec![
        onnx_node(
            "Conv",
            &["x", "conv_w", "conv_b"],
            &["conv_out"],
            &[
                onnx_attr_ints("kernel_shape", &[48, 8]),
                onnx_attr_ints("strides", &[48, 8]),
            ],
        ),
        onnx_node(
            "Squeeze",
            &["conv_out"],
            &["sq_out"],
            &[onnx_attr_ints("axes", &[2])],
        ),
        onnx_node(
            "Transpose",
            &["sq_out"],
            &["tr_out"],
            &[onnx_attr_ints("perm", &[0, 2, 1])],
        ),
        onnx_node("Softmax", &["tr_out"], &["y"], &[onnx_attr_int("axis", 2)]),
    ];
    onnx_model("synthetic_rec", &[input], &[output], &initializers, &nodes)
}

fn write_synthetic_ppocrv6_dir(root: &Path) {
    let det_dir = root.join("det");
    let rec_dir = root.join("rec");
    std::fs::create_dir_all(&det_dir).unwrap();
    std::fs::create_dir_all(&rec_dir).unwrap();

    let det_yml = "\
Global:
  model_name: PP-OCRv6_small_det
PostProcess:
  name: DBPostProcess
  thresh: 0.3
  box_thresh: 0.5
  max_candidates: 1000
  unclip_ratio: 1.5
PreProcess:
  transform_ops:
  - DecodeImage:
      img_mode: BGR
      channel_first: false
  - DetResizeForTest: null
  - NormalizeImage:
      scale: 1./255.
      mean:
      - 0.485
      - 0.456
      - 0.406
      std:
      - 0.229
      - 0.224
      - 0.225
      order: hwc
  - ToCHWImage: null
";
    let rec_yml = "\
Global:
  model_name: PP-OCRv6_small_rec
PreProcess:
  transform_ops:
  - RecResizeImg:
      image_shape:
      - 3
      - 48
      - 320
PostProcess:
  name: CTCLabelDecode
  character_dict:
  - 日
  - 本
  - 語
";
    std::fs::write(det_dir.join("inference.onnx"), build_synthetic_det_onnx()).unwrap();
    std::fs::write(det_dir.join("inference.yml"), det_yml).unwrap();
    std::fs::write(rec_dir.join("inference.onnx"), build_synthetic_rec_onnx()).unwrap();
    std::fs::write(rec_dir.join("inference.yml"), rec_yml).unwrap();
}

/// Build a 1000x600 spread PDF with dark ink blocks on both left and right pages,
/// one low-confidence smudge on the right page, and a clean center gutter so `pdfukei`
/// splits it into 2 pages.
fn build_spread_scan_pdf() -> Vec<u8> {
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let mut ops = Vec::new();

    // Left page text lines (2 high-contrast horizontal dark bars)
    for y in [420.0f32, 300.0] {
        ops.push(Operation::new("g", vec![Object::Real(0.02)]));
        ops.push(Operation::new(
            "re",
            vec![
                Object::Real(80.0),
                Object::Real(y),
                Object::Real(280.0),
                Object::Real(32.0),
            ],
        ));
        ops.push(Operation::new("f", vec![]));
    }

    // Right page text line (1 high-contrast horizontal dark bar)
    ops.push(Operation::new("g", vec![Object::Real(0.02)]));
    ops.push(Operation::new(
        "re",
        vec![
            Object::Real(600.0),
            Object::Real(380.0),
            Object::Real(260.0),
            Object::Real(32.0),
        ],
    ));
    ops.push(Operation::new("f", vec![]));

    // Right page faint smudge bar (detected by DBNet, but CTC confidence ~0.27 < 0.5 -> excluded!)
    ops.push(Operation::new("g", vec![Object::Real(0.26)]));
    ops.push(Operation::new(
        "re",
        vec![
            Object::Real(600.0),
            Object::Real(220.0),
            Object::Real(200.0),
            Object::Real(32.0),
        ],
    ));
    ops.push(Operation::new("f", vec![]));

    // Uniform center gutter shadow x=485..515
    ops.push(Operation::new("g", vec![Object::Real(0.95)]));
    ops.push(Operation::new(
        "re",
        vec![
            Object::Real(485.0),
            Object::Real(0.0),
            Object::Real(30.0),
            Object::Real(600.0),
        ],
    ));
    ops.push(Operation::new("f", vec![]));

    let content_bytes = Content { operations: ops }.encode().unwrap();
    let content_id = doc.add_object(Stream::new(dictionary! {}, content_bytes));
    let page_id = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "MediaBox" => vec![0.into(), 0.into(), 1000.into(), 600.into()],
        "Contents" => content_id,
        "Resources" => dictionary! {},
    });
    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => vec![Object::Reference(page_id)],
            "Count" => 1,
        }),
    );
    let catalog_id = doc.add_object(dictionary! {
        "Type" => "Catalog",
        "Pages" => pages_id,
    });
    doc.trailer.set("Root", catalog_id);
    let mut buf = Vec::new();
    doc.save_to(&mut buf).unwrap();
    buf
}

#[test]
fn e2e_cli_ocr_dry_run_json_splits_spread_and_extracts_japanese_lines() {
    let dir = tempfile::tempdir().unwrap();
    let pdf_path = dir.path().join("spread.pdf");
    let pdf_bytes = build_spread_scan_pdf();
    std::fs::write(&pdf_path, &pdf_bytes).unwrap();

    let model_dir = dir.path().join("ppocrv6_small");
    write_synthetic_ppocrv6_dir(&model_dir);

    let out = Command::new(pdfukei_bin())
        .args([
            "--ocr",
            "--ocr-model",
            "small",
            "--ocr-model-dir",
            model_dir.to_str().unwrap(),
            "--ocr-min-score",
            "0.5",
            "--direction",
            "ltr",
            "--dry-run",
            "--format",
            "json",
            pdf_path.to_str().unwrap(),
        ])
        .output()
        .expect("run pdfukei");

    assert!(
        out.status.success(),
        "expected exit 0, stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );

    let json: serde_json::Value =
        serde_json::from_slice(&out.stdout).expect("valid JSON on stdout");
    assert_eq!(json["output_pages"], 2);

    let ocr = json
        .get("ocr")
        .expect("ocr field must exist when --ocr is set");
    assert_eq!(ocr["model"], "small");
    assert_eq!(ocr["model_source"], "explicit_dir");

    let ocr_pages = ocr["pages"].as_array().expect("ocr.pages array");
    assert_eq!(
        ocr_pages.len(),
        2,
        "OCR must run separately on each post-split output page"
    );

    // Left output page had 2 dark text bars; right output page had 1 dark text bar (+ 1 low-score smudge filtered out!).
    let p1_lines = ocr_pages[0]["lines"].as_array().expect("page 1 lines");
    let p2_lines = ocr_pages[1]["lines"].as_array().expect("page 2 lines");
    assert_eq!(
        p1_lines.len(),
        2,
        "left page must detect 2 lines: {p1_lines:?}"
    );
    assert_eq!(
        p2_lines.len(),
        1,
        "right page must detect 1 high-confidence line (filtering out smudge): {p2_lines:?}"
    );

    for line in p1_lines.iter().chain(p2_lines.iter()) {
        let text = line["text"].as_str().unwrap();
        assert!(
            text.contains('日'),
            "expected Japanese token '日', got {text}"
        );
        let score = line["confidence"].as_f64().unwrap();
        assert!(
            score >= 0.5,
            "confidence below min_score was not filtered: {score}"
        );
        assert_eq!(line["quad"].as_array().unwrap().len(), 4);
        assert!(line["polygon"].as_array().unwrap().len() >= 4);
    }

    // Lowering `--ocr-min-score 0.2` must allow the faint smudge on page 2 through (2 lines on page 2),
    // proving the filter is actually excluding a real low-score detection rather than DBNet missing it!
    let low_thresh_out = Command::new(pdfukei_bin())
        .args([
            "--ocr",
            "--ocr-model-dir",
            model_dir.to_str().unwrap(),
            "--ocr-min-score",
            "0.2",
            "--direction",
            "ltr",
            "--dry-run",
            "--format",
            "json",
            pdf_path.to_str().unwrap(),
        ])
        .output()
        .expect("run pdfukei low threshold");
    assert!(low_thresh_out.status.success());
    let low_json: serde_json::Value = serde_json::from_slice(&low_thresh_out.stdout).unwrap();
    assert_eq!(
        low_json["ocr"]["pages"][1]["lines"]
            .as_array()
            .unwrap()
            .len(),
        2,
        "faint smudge must appear when min_score is lowered to 0.2"
    );

    // Also verify `--no-split` keeps the page unsplit (1 output page) and runs OCR on it.
    let no_split_out = Command::new(pdfukei_bin())
        .args([
            "--no-split",
            "--ocr",
            "--ocr-model-dir",
            model_dir.to_str().unwrap(),
            "--dry-run",
            "--format",
            "json",
            pdf_path.to_str().unwrap(),
        ])
        .output()
        .expect("run pdfukei --no-split");
    assert!(no_split_out.status.success());
    let no_split_json: serde_json::Value = serde_json::from_slice(&no_split_out.stdout).unwrap();
    assert_eq!(no_split_json["output_pages"], 1);
    assert_eq!(no_split_json["ocr"]["pages"].as_array().unwrap().len(), 1);
    assert_eq!(
        no_split_json["ocr"]["pages"][0]["lines"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
}

#[test]
fn e2e_cli_ocr_rejects_invalid_model_dir_or_score_without_modifying_input() {
    let dir = tempfile::tempdir().unwrap();
    let pdf_path = dir.path().join("input.pdf");
    let original_bytes = build_spread_scan_pdf();
    std::fs::write(&pdf_path, &original_bytes).unwrap();

    // Missing model directory
    let missing_dir = dir.path().join("does_not_exist");
    let out = Command::new(pdfukei_bin())
        .args([
            "--ocr",
            "--ocr-model-dir",
            missing_dir.to_str().unwrap(),
            pdf_path.to_str().unwrap(),
        ])
        .output()
        .expect("run pdfukei");
    assert!(
        !out.status.success(),
        "must fail on missing --ocr-model-dir"
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("--ocr-model-dir") && stderr.contains("does not exist"),
        "expected specific --ocr-model-dir error, got: {stderr}"
    );
    assert!(
        !dir.path().join("input_single.pdf").exists(),
        "must not write output PDF on model validation failure"
    );
    assert_eq!(
        std::fs::read(&pdf_path).unwrap(),
        original_bytes,
        "input PDF must remain untouched on error"
    );

    // Out-of-range --ocr-min-score (> 1.0 and < 0.0)
    for bad_val in ["1.5", "-0.2"] {
        let bad_score = Command::new(pdfukei_bin())
            .args([
                "--ocr",
                "--ocr-min-score",
                bad_val,
                "--dry-run",
                pdf_path.to_str().unwrap(),
            ])
            .output()
            .expect("run pdfukei");
        assert!(
            !bad_score.status.success(),
            "must fail on --ocr-min-score {bad_val}"
        );
        let score_stderr = String::from_utf8_lossy(&bad_score.stderr);
        assert!(
            score_stderr.contains("--ocr-min-score"),
            "expected --ocr-min-score validation error, got: {score_stderr}"
        );
        assert_eq!(std::fs::read(&pdf_path).unwrap(), original_bytes);
    }
}

//! Core library integration tests (single compiled harness).

#[allow(dead_code)]
#[path = "../common/mod.rs"]
mod common;

mod batch_input_validation;
mod clean_dewarp;
mod clean_figure_protection;
mod clean_geometry_parity;
mod clean_ink;
mod clean_layer1_attributes;
mod clean_layer2;
mod clean_mono_despeckle;
mod clean_plan_parity;
mod clean_single_page_size;
mod clean_super_res;
mod clean_text_enhance;
mod integration_test;
mod ocr_sidecar;
mod pdf_text_embed;
mod redact_hidden;
mod redact_hidden_slice2;
mod redact_hidden_slice3;
mod speculative;

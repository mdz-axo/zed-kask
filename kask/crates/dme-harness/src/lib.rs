#![forbid(unsafe_code)]
//! The dme-harness library — the harness's modules, shared between the
//! CLI bin and the instrument's tests.
//!
//! The lib target exists so the order-oracle test (tests/mt_order.rs)
//! pins the PRODUCTION problem order, not a mirrored copy of the
//! algorithm — a mirror can only ever verify itself (a fake oracle;
//! found at consolidation P4 when the mirrored init_by_array never
//! terminated). Tests import `dme_harness::*`; the bin is a thin CLI
//! over the same modules.
//!
//! The probe and adapter-serving legs talk to a llama.cpp server the
//! operator runs (`serving`); the converter, contrast, direct-edit and
//! adapter-producer legs are pure math over files. The separate
//! `dme-capture` binary (feature `capture`) is the activation-capture
//! producer; `contrast` and `convert` continue to consume its
//! manifest/f32 contract.
//!
//! **Reference model:** Takehi, Teoh, Zhang & Khattab, *Sparks of
//! Weight-Space Programming* (MIT CSAIL, 2026), held as operator-owned
//! own-words commentary in `zk-ref-open`
//! `weight-space-programming-commentary.md`.

pub mod adapter_capture;
pub mod capture_manifest;
pub mod config;
pub mod conformance;
pub mod contrast;
pub mod convert;
pub mod edit;
pub mod gate;
pub mod gguf;
pub mod gguf_writer;
pub mod hf_map;
pub mod lora;
pub mod mt;
pub mod probe;
pub mod problems;
pub mod prompt_export;
pub mod receipt;
pub mod serving;

#[cfg(test)]
mod test_util;

#![forbid(unsafe_code)]
#![warn(clippy::let_underscore_future)]
//! Shared IPC protocol and domain wire constants/types for hKask MCP servers,
//! GPUI panels, and `kask_bridge`.
//!
//! Extracted from `hkask-types` (Slice S7 Shape A+) so edits to domain wire
//! constants or IPC payloads no longer invalidate the 20+ core crates
//! (`hkask-storage`, `hkask-memory`, `hkask-regulation`, `agent`, etc.) that
//! depend on `hkask-types` without touching IPC/wire shapes.
//!
//! **Reference models:** the Model Context Protocol specification (held in
//! `zk-ref-open` as `mcp-spec.html`) for JSON-RPC tool payloads; Nostr event
//! kinds follow the NIPs held in `zk-ref-open` (`nostr-nip-*.md`).

pub mod curator_wire;
pub mod inference_ipc;
pub mod kanban_wire;
pub mod media_wire;
pub mod nostr_wire;
pub mod scenarios_wire;
pub mod steer_core;
pub mod wallet_wire;

# Workspace Implementation Plan

> **For agentic workers:** Use executing-plans inline.

**Goal:** Reduce session load and layout work and simplify reading and editing.

**Architecture:** Keep SQLite reads batched, egui lists virtualized and the editor contextual. Inspect the runtime OpenGL context.

**Tech Stack:** Rust, rusqlite, egui, Glow.

**Spec:** ../specs/2026-12-29-workspace-design.md

## Global Constraints
English UI, portable Windows build, synthetic tests, no subagents. Preserve unsaved edits, backups and job validation.

## Review Focus
Mixed session IDs, malformed parts, long histories, narrow screens and queue access after closing.

### 1. Session loading
- [ ] Benchmark `load_messages` in `src/db.rs` on 1,000 synthetic assistant messages. Check isolation and ordinal ordering.
- [ ] Replace per-message selects with one parts query per session. Run `cargo test db::tests`.
### 2. Workspace
- [ ] Test `src/app.rs` frame labels for reading, editing and queue. Check long lists in `cargo test long_history -- --nocapture`.
- [ ] Update `src/ui.rs`, `src/ai_ui.rs`, `src/ai.rs`: collapse unused panels, virtualize target rows, avoid preview and tab copies, share styling and expose queue.
### 3. Graphics and verification
- [ ] Check `src/main.rs` renderer with a temporary database. Show renderer in About. Run `cargo fmt --check`, `cargo test`, `cargo build --release` and validate the archive.

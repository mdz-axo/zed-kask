# Profile: HuggingFace Follows (Transport + Adaptive Lisp Filter)

**Kind:** `huggingface_follows`

**Architecture (D vs P):** Rust (`hkask-listen huggingface-raw`) resolves
`kask://credentials/hf_token` in-process via `hkask-keystore` (`Zeroizing`) and
projects `/api/models` + `/api/datasets` to compact JSON; filtering policy
(original post-training vs. derivative quant mirrors) lives in
`.agents/skills/listening/filters/huggingface.lisp` and runs via `lisp_eval`.

## Procedure

1. Fetch compact projected JSON via `hkask-listen huggingface-raw`:
   ```bash
   cargo run -q -p hkask-listen -- huggingface-raw \
     --credential-ref "kask://credentials/hf_token" \
     --window-hours 720 \
     --output "$RUN_DIR/hf-raw.json"
   ```
2. Run the adaptive Lisp filter via `lisp_eval` (`form_path` must point to the
   installed global skills path `~/.agents/skills/listening/filters/huggingface.lisp`
   or a scratch copy under `/tmp/*.lisp`):
   - `form_path`: `~/.agents/skills/listening/filters/huggingface.lisp` (or `/tmp/huggingface.lisp`)
   - `env_path`: `"$RUN_DIR/hf-raw.json"`
3. Surface any `gaps` recorded in `hf-raw.json` (when `"status": "partial"`) in
   `coverage.json`.

## Bounds

- Read-only. No likes, follows, uploads, or downloads of model weights.
- Secrets stay in the OS keychain; never echo or write the token to disk.

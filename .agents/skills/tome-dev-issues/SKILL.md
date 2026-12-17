---
name: tome-dev-issues
description: >-
  Read, investigate, fix, and resolve UI issues queued from Tome's dev-only
  element picker in `.tome-dev/issues.json`. Activate when the user asks to
  triage, inspect, or fix open dev issues.
---

# Tome Dev Issues Queue

When the user asks to fix or review queued UI issues from the dev overlay:

1. Read `.tome-dev/issues.json` and filter to entries where `"status": "open"`.
2. For each open issue:
   - Use `target.svelteFile`, `target.svelteLine`, `target.componentStack`, and `target.selector` to jump straight to the exact component and lines (via `read_file` with `StartLine`/`EndLine`) without whole-file sweeps.
   - Check `context` (`activeTab`, `activePortfolio`, `theme`, `viewport`, `recentErrors`) for reproduction details.
   - If `attachmentPath` is set (e.g., `.tome-dev/attachments/iss-*.png`), inspect it with `read_file`.
3. Implement and verify the fix (frontend: `npm --prefix web run check && npm --prefix web run build` if production bundle verification is requested; Rust if backend is involved).
4. Once verified, update the fixed entry in `.tome-dev/issues.json`:
   - Set `"status": "resolved"`
   - Set `"updatedAt"` to the current ISO-8601 UTC timestamp
   - Set `"resolutionNote"` to a concise 1-line summary of the fix and verification.
   The open Dev Issues drawer polls `.tome-dev/issues.json` and reflects the resolved status automatically.

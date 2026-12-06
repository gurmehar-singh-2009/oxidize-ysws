# Taste

- When the assistant is blocked on something only the user can supply (credentials, account registration, product decisions), write it up as a markdown document in the repo for the user to review and implement themselves rather than asking inline. Confidence: 0.7
- Validation and authorization must be enforced server-side as the source of truth; client-side checks are only defense-in-depth and must never be the sole gate. Confidence: 0.8
- When asking for a small deliverable (commit message, snippet), wants just the output itself — no preamble, narration, or surrounding explanation. Confidence: 0.55
- Wants this codebase treated as production: dependency vulnerability auditing (e.g. a committed script wrapping `cargo audit`, wired into CI) rather than ad-hoc manual checks. Confidence: 0.65
- CI must be fast and compile the project exactly once per push: consolidate workflows/pipelines to build a single artifact that downstream jobs (tests, deploy) reuse, rather than each script or workflow recompiling. Confidence: 0.7

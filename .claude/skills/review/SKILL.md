---
name: review
description: Review a push to chi for correctness bugs and broken house rules, and report the findings. Use on a push event or when asked to review a commit range.
---

# Review

1. Take the pushed range (`<before>..<after>`) and read every commit in it end to end, the diff and the code around it. Look hardest at the seams: the routes and the role each one requires, what a builder runs over ssh, what reaches a page or a log (a secret value never does), SQL migrations, and the nix module's options against what the crates read from the environment.
2. Hold it to the house rules:
   - rustfmt only on the files a commit touches; the tree is not formatted as a whole;
   - functions stay under a McCabe complexity of 15 and repeat no block another function already has;
   - at most one comment block per commit, and only for what the code cannot say;
   - conventional commit titles, lowercase, describing the code that changed;
   - no chi hostname or URL literal in source or CI: it comes from `CHI_URL` or a build-time value;
   - new non-trivial logic lands with a small test.
3. Dispatch the `check` recipe to a builder, and `test` when anything under `crates/`, `Cargo.toml` or `Cargo.lock` moved. Never run them here.
4. Report each finding as `<file>:<line>`, what goes wrong and when, most severe first, then the recipes and their result. No finding: say so in one line. Change nothing and push nothing.

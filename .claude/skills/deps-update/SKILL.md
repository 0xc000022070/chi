---
name: deps-update
description: Update chi's dependencies on a schedule and open one pull request with the security findings and the verdict per package. Use for a scheduled dependency update or when asked to bump dependencies.
---

# Dependency update

The output is one pull request from a `deps/<yyyy-mm-dd>` branch. Never push to `main`. The house rules in the `review` skill hold here.

## What pins what

| ecosystem | files | registry |
|---|---|---|
| crates.io | `Cargo.toml` at the root (`[workspace.dependencies]`), `crates/*/Cargo.toml`, `Cargo.lock` | `https://crates.io/api/v1/crates/<name>` |
| Nix | `flake.lock` (nixpkgs on nixos-unstable) | `nix flake update nixpkgs` |

Resolve the lock with the toolchain the flake pins, never a newer one: `nix develop -c cargo update -p <name> --precise <version>`. A version requirement in a `Cargo.toml` moves only for a major.

## What to take

- A patch or minor release: always the newest.
- A major (the first nonzero component moves, so `0.4` to `0.5` is a major) or a pre-release: only when all three hold:
  1. it was published at least 3 days ago, by the registry's own timestamp;
  2. it has no open advisory in OSV (`curl -s https://api.osv.dev/v1/query -d '{"version":"<v>","package":{"name":"<name>","ecosystem":"crates.io"}}'`);
  3. the checks below pass with it.
  Otherwise keep the newest minor or patch of the current major.
- A nixpkgs bump counts as a minor; the checks decide it.

## Checks

Dispatch the `check` and `test` recipes to a builder, never run them here. A package that breaks a check is reverted to the newest version that passes, and the run goes on with the rest.

## The pull request

One commit, `chore(deps): <what moved>`, its body listing the packages and versions. The PR body holds one table, a row per package considered:

| package | ecosystem | from | to | kind | published | advisories | verdict |
|---|---|---|---|---|---|---|---|

`advisories` names every OSV id open against the current and the target version, or `none`. `verdict` is `taken` or `held: <reason>` (too new, an advisory, a failing check and which). Below the table, the recipes that ran with their result. With nothing to take, open no PR; the run ends with the table as its note.

<p align="center">
  <img src="assets/banner.png" alt="tsuka (柄) — Cut the slop. Keep the code." width="900" />
</p>

<p align="center">
  <b>Whole-program TypeScript linter for the structural bloat coding agents leave behind.</b>
</p>

<p align="center">
  <a href="https://github.com/PfauLabs/tsuka/releases/latest"><img src="https://img.shields.io/github/v/release/PfauLabs/tsuka" alt="Latest release"></a>
  <a href="https://www.npmjs.com/package/@pfaulabs/tsuka"><img src="https://img.shields.io/npm/v/@pfaulabs/tsuka" alt="npm version"></a>
  <a href="https://github.com/PfauLabs/tsuka/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/PfauLabs/tsuka/ci.yml?label=CI" alt="CI"></a>
  <a href="#getting-started"><img src="https://img.shields.io/badge/TypeScript%207-tsrs%20%C2%B7%20prebuilt-2f81f7" alt="Built on tsrs (TypeScript 7), prebuilt native binaries"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue" alt="MIT license"></a>
</p>

<p align="center">
  <img src="assets/demo-check.png" width="900" alt="tsuka check output on RooCodeInc/Roo-Code showing overwide-contract and semantic-clone with evidence, fix, and legit if">
</p>

`tsc`, Oxlint, Biome, and ESLint inspect one file at a time; Knip finds dead exports. Coding agents fail *between* files: optional parameters every caller passes non-null, copy-pasted logic with renamed locals, hollow wrappers, unreferenced config fields, and blocking sync I/O hidden behind async helpers.

**tsuka** (*柄*) type-checks your whole `tsconfig.json` project in Rust on [`tsrs`](https://github.com/oxc-project/tsrs) (TypeScript 7) and proves those cross-file defects deterministically — no LLM, byte-identical output, **0.22s on 87k lines (`continue`), 0.44s on 80k lines with full `node_modules` (`Roo-Code`), 0.73s on 286k lines (`outline`)**.

## Getting started

Run directly in any TypeScript project (no Rust toolchain needed):

```bash
npx @pfaulabs/tsuka check                # lint the project (all 17 rules)
npx @pfaulabs/tsuka check --profile slop # only the 4 highest-precision rules
npx @pfaulabs/tsuka fix --dry-run        # preview mechanical fixes
npx @pfaulabs/tsuka fix                  # apply fixes, verified with tsrs
```

Ships prebuilt native binaries for **macOS** (arm64, x64), **Linux** (x64, arm64 glibc), and **Windows** (x64). Works on Node 18+ against any `tsconfig.json`.

<details>
<summary><b>Other install methods &amp; CLI flags (devDependency, Nix, Cargo, JSON/SARIF, exit codes)</b></summary>

```bash
npm install -D @pfaulabs/tsuka           # install locally as `npx tsuka`
nix run github:PfauLabs/tsuka -- check .    # Nix flake (binary cache via pfaulabs.cachix.org)
cargo install --git https://github.com/PfauLabs/tsuka tsuka
```

Standalone archives are also attached to [GitHub Releases](https://github.com/PfauLabs/tsuka/releases).

```bash
tsuka check path/to/pkg --only pass-through,semantic-clone
tsuka check . --ignore time-in-test,module-cycle
tsuka check . --format json
tsuka check . --format sarif > tsuka.sarif
tsuka fix . --only overwide-contract --allow-dirty
```

Supports `--profile` (`slop`, `architecture`, `experimental`, `all`), `--only`, `--ignore`, `--format` (`text`, `json`, `sarif`), `--color` (`auto`, `always`, `never`), `--baseline`, `--write-baseline`, `--dry-run`, and `--allow-dirty`. Exit codes: `0` clean, `1` findings, `2` config or I/O error.

</details>

## Features

<img align="right" width="52%" hspace="16" src="assets/demo-fix.png" alt="tsuka fix applying mechanical fixes verified in memory with tsrs, with a git diff">

### Mechanical fixes, verified by `tsrs`

`tsuka fix` narrows `overwide-contract` types and dead null guards, deletes pure `write-only-state` fields and `unused-contract-member` declarations, strips overridden defaults, re-exports or inlines `pass-through` wrappers, and removes stale suppressions.

Every batch is type-checked in memory with `tsrs`; breaking edits are bisected out automatically. Without `--allow-dirty`, it refuses a tree with uncommitted changes and will not edit files git does not track.

<br clear="all">

### Built for coding agents and CI

Every finding prints the span, `evidence`, a concrete `fix`, `legit_if`, a ready-to-paste `suppress` comment, and a line-free `fingerprint` (`--format json`) — so agents repair the architecture instead of silencing warnings.

Install the [Pfau Labs agent plugin](https://github.com/PfauLabs/linters-agent-plugins) once for Claude Code, Codex, and Antigravity (covers `tsuka`, `korsai`, `kotachi`, and `jakiri`):

```bash
# Claude Code
claude plugin install deslop-linters --marketplace PfauLabs/linters-agent-plugins
# Codex
codex plugin marketplace add PfauLabs/linters-agent-plugins
codex plugin add deslop-linters@deslop-linters
# Antigravity
agy plugin install https://github.com/PfauLabs/linters-agent-plugins
```

Without the plugin, add one line to `AGENTS.md` or `CLAUDE.md`:

> After TypeScript changes, run `npx @pfaulabs/tsuka check --format json` and fix what it reports (or add `// tsuka-ignore[<rule>]: <reason>` only when `legit if` holds).

### Honest about real TypeScript builds

- **Published packages stay safe.** Reads `package.json` (`exports`, `main`, `module`, `types`, including monorepo workspace packages) so library APIs never get closed-world findings, while CLI-only `bin` apps are checked in full.
- **Tests and generated code are understood.** Tests count as real call-site variation (mocks, alternate arguments, test seams), and `@generated`, `@ts-nocheck`, stories, mocks, fixtures, benchmarks, and E2E files are left out of production rules.
- **Callers outside `tsconfig.json` count.** Tests, scripts, and other files below the project root that `tsconfig.json` leaves out but that import its files are read as evidence and type-checked by `tsuka fix`; nothing in them is reported or edited. A module loaded with an untyped `require()` is treated as used in ways tsuka cannot see.
- **No nondeterminism or partial guesswork.** Runs strictly on ordered maps/sets for byte-identical output across threads, accounts for unchecked index access when `noUncheckedIndexedAccess` is off, and aborts with exit code `2` on invalid config.

## What it checks

All **17 rules** run by default. Rules enter **`slop`** only after proving **~80%+ precision** on agent-written TypeScript; noisy rules were retired rather than shipped.

| Rule (`slop`) | Precision | Autofix | Catches |
|---|---:|:---:|---|
| [`semantic-clone`](docs/rules/semantic-clone.md) | 95% | — | Functions with identical normalized bodies and symbols |
| [`undistinguished-error`](docs/rules/undistinguished-error.md) | 89% | — | Internal `Error` subclasses never distinguished in code |
| [`overwide-contract`](docs/rules/overwide-contract.md) | 80% | Yes | Optional or nullable params/returns never passed nullish |
| [`pass-through`](docs/rules/pass-through.md) | 80% | Yes | Wrappers forwarding every parameter unchanged |

Plus **3 `architecture`** and **10 `experimental`** rules (every rule has a page and regression variants under [`docs/rules/`](docs/rules/)):

| Group | Rules |
|---|---|
| **Architecture** | [`field-leak`](docs/rules/field-leak.md) · [`module-cycle`](docs/rules/module-cycle.md) · [`single-impl-abstraction`](docs/rules/single-impl-abstraction.md) |
| **Hollow layers** | [`pass-through-layer`](docs/rules/pass-through-layer.md) · [`fake-implementation`](docs/rules/fake-implementation.md) |
| **Overwide contracts & state** | [`invariant-argument`](docs/rules/invariant-argument.md) *(autofix)* · [`speculative-generic`](docs/rules/speculative-generic.md) · [`unused-contract-member`](docs/rules/unused-contract-member.md) *(autofix)* · [`write-only-state`](docs/rules/write-only-state.md) *(autofix)* · [`inert-config-field`](docs/rules/inert-config-field.md) |
| **Errors, async & tests** | [`stringly-matched-error`](docs/rules/stringly-matched-error.md) · [`blocking-in-async`](docs/rules/blocking-in-async.md) · [`time-in-test`](docs/rules/time-in-test.md) |

## Measured on real repositories

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/corpus-signal-dark.png">
    <img src="assets/corpus-signal-light.png" width="900" alt="Corpus signal: agent-written repos average 0.75 findings/KLOC vs 0.27–0.42 for reference repos; post-fix precision 80%–95% across calibrated rules">
  </picture>
</p>

Measured across **17 real-world TypeScript repositories** (**989 KLOC** of production TypeScript), after tuning and hand-labeling **447 findings** across a 41-project corpus.

**Speed (`v0.3.1`, all 17 rules, Apple Silicon):** `valibot` (59k lines) **0.19s** · `continue/core` (87k lines) **0.22s** · `Roo-Code` (80k lines, full `node_modules`) **0.44s** · `outline` (286k lines, source-only) **0.73s**.

<details>
<summary><b>Full 17-repository corpus &amp; precision tables</b></summary>

| Repository | Kind | Prod KLOC | Findings (`all`) | /KLOC | `slop` | Wall time |
|---|---|---:|---:|---:|---:|---:|
| [`colinhacks/zod`](https://github.com/colinhacks/zod) | reference-lib | 44.0 | 21 | 0.48 | 12 | 0.30s |
| [`sindresorhus/got`](https://github.com/sindresorhus/got) | reference-lib | 12.9 | 10 | 0.77 | 3 | 0.10s |
| [`sindresorhus/ky`](https://github.com/sindresorhus/ky) | reference-lib | 5.4 | 1 | 0.19 | 0 | 0.02s |
| [`pmndrs/zustand`](https://github.com/pmndrs/zustand) | reference-lib | 1.8 | 0 | 0.00 | 0 | 0.04s |
| [`fabian-hiller/valibot`](https://github.com/fabian-hiller/valibot) (`library`) | reference-lib | 59.3 | 2 | 0.03 | 0 | 0.16s |
| [`trpc/trpc`](https://github.com/trpc/trpc) (`packages/server`) | reference-lib | 12.9 | 3 | 0.23 | 2 | 0.06s |
| [`vitejs/vite`](https://github.com/vitejs/vite) (`src/node`) | reference-lib | 46.0 | 60 | 1.31 | 23 | 0.06s |
| [`modelcontextprotocol/typescript-sdk`](https://github.com/modelcontextprotocol/typescript-sdk) (`core`) | reference-lib | 4.3 | 0 | 0.00 | 0 | 0.04s |
| [`mobxjs/mobx`](https://github.com/mobxjs/mobx) (`packages/mobx`) | reference-lib | 8.0 | 3 | 0.37 | 0 | 0.02s |
| [`vercel/ai`](https://github.com/vercel/ai) (`packages/ai`) | reference-lib | 66.4 | 10 | 0.15 | 0 | 0.24s |
| [`outline/outline`](https://github.com/outline/outline) | reference-app | 286.5 | 80 | 0.28 | 23 | 0.55s |
| [`immich-app/immich`](https://github.com/immich-app/immich) (`server`) | reference-app | 65.9 | 16 | 0.24 | 3 | 0.29s |
| [`RooCodeInc/Roo-Code`](https://github.com/RooCodeInc/Roo-Code) (`src`) | agent | 80.5 | 74 | 0.92 | 14 | 0.25s |
| [`continuedev/continue`](https://github.com/continuedev/continue) (`core`) | agent | 87.2 | 76 | 0.87 | 16 | 0.15s |
| [`cline/cline`](https://github.com/cline/cline) (`apps/vscode`) | agent | 131.8 | 70 | 0.53 | 27 | 0.18s |
| [`cline/cline`](https://github.com/cline/cline) (`apps/cli`) | agent | 62.0 | 49 | 0.79 | 30 | 0.18s |
| [`browserbase/stagehand`](https://github.com/browserbase/stagehand) (`packages/cli`) | agent | 14.4 | 13 | 0.91 | 4 | 0.04s |

Hand-labeled post-fix precision (447 audited findings across the 41-project corpus + `v0.3.0` spot audits):

| Rule | Profile | Audited TP | Audited Total | Precision | Notes |
|---|---|---:|---:|---:|---|
| `semantic-clone` | `slop` | 21 | 22 | **95%** | AI corpus sample (~80–85% population) |
| `undistinguished-error` | `slop` | 8 | 9 | **89%** | 100% (6/6) on AI apps |
| `time-in-test` | `experimental` | 10 | 12 | **83%** | Post-fix spot audit |
| `overwide-contract` | `slop` | 12 | 15 | **80%** | Ref noise −45% after unchecked-index & Drizzle guards |
| `pass-through` | `slop` | 16 | 20 | **80%** | Local closures & callback `new` factories excluded |
| `invariant-argument` | `experimental` | 11 | 14 | **79%** | Ambient DI defaults & `T \| undefined` excluded |
| `stringly-matched-error` | `experimental` | 7 | 7 | **100%** | `v0.3.0` 31-package audit (`zod`, `Roo-Code`, `cline`) |
| `fake-implementation` | `experimental` | 2 | 2 | **100%** | `v0.3.0` 31-package audit (`continue`, `cline`) |
| `inert-config-field` | `experimental` | 2 | 2 | **100%** | `v0.3.0` 31-package audit (`immich`, `cline`) |

</details>

## Configuration & suppressions

Every option is optional. Add `tsuka.toml` in the project root when you want to pin a profile or exclude paths:

```toml
profile = "slop"
ignore = ["time-in-test"]
exclude_paths = ["src/legacy/**"]

[rules.module-cycle]
enabled = true
```

As with tsconfig `exclude`, an `exclude_paths` entry that names a directory (no wildcard in the last segment, or a trailing `/`) excludes everything below it.

**Suppressions** always require a reason; stale ones are reported as notes and removed by `tsuka fix`:

```ts
// tsuka-ignore[pass-through]: pins the store type for every component
export const useAppDispatch = () => useDispatch<AppDispatch>();

// tsuka-ignore-file[module-cycle]: intentional mutually recursive AST visitor
```

Adopt incrementally with `--write-baseline tsuka-baseline.json` / `--baseline tsuka-baseline.json` (hashes line-free fingerprints), or upload `--format sarif` directly to GitHub code scanning.

---

Part of the [Pfau Labs `#deslop` linters](https://github.com/orgs/PfauLabs/repositories?q=topic:deslop) — **tsuka** for TypeScript, [`korsai`](https://github.com/PfauLabs/korsai) for Rust, [`kotachi`](https://github.com/PfauLabs/kotachi) for Kotlin, and [`jakiri`](https://github.com/PfauLabs/jakiri) for Java. See [`AGENTS.md`](AGENTS.md) for development notes and invariants. Licensed under [MIT](LICENSE).

<p align="center">
  <img src="assets/banner.png" alt="tsuka (柄) — Cut the slop. Keep the code." width="760" />
</p>

<p align="center">
  <strong>Deterministic TypeScript linter against AI slop — whole-program semantic analysis in Rust for coding agents and teams.</strong>
</p>

<p align="center">
  <a href="https://www.npmjs.com/package/@onemorelint/tsuka"><img src="https://img.shields.io/npm/v/@onemorelint/tsuka" alt="npm version"></a>
  <a href="https://www.npmjs.com/package/@onemorelint/tsuka"><img src="https://img.shields.io/npm/dm/@onemorelint/tsuka" alt="npm downloads"></a>
  <a href="https://github.com/OneMoreLint/tsuka/actions/workflows/ci.yml"><img src="https://github.com/OneMoreLint/tsuka/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <a href="#install--usage"><img src="https://img.shields.io/badge/prebuilt-macOS%20%7C%20Linux%20%7C%20Windows-2f81f7" alt="Prebuilt for macOS, Linux and Windows"></a>
  <a href="#using-with-coding-agents"><img src="https://img.shields.io/badge/agent%20plugin-Claude%20Code%20%7C%20Codex%20%7C%20Antigravity-8a63d2" alt="Agent plugin for Claude Code, Codex and Antigravity"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue" alt="MIT license"></a>
</p>

<p align="center">
  <a href="#install--usage">Install &amp; Usage</a> &nbsp;·&nbsp;
  <a href="#why-tsuka">Why tsuka?</a> &nbsp;·&nbsp;
  <a href="#rules">Rules (17)</a> &nbsp;·&nbsp;
  <a href="#using-with-coding-agents">Coding Agents</a> &nbsp;·&nbsp;
  <a href="#development">Development</a>
</p>

---

Coding agents routinely produce code that passes `tsc`, ESLint, and tests while quietly accumulating structural slop: hollow pass-through wrappers, defensive `| null` contracts no caller ever passes `null` to, invariant parameters, single-implementation interfaces, speculative generics, alpha-renamed clones, leaked class state, runtime import cycles, and flaky test clocks.

`tsuka` catches that whole-program slop **deterministically** in Rust (built on [`tsrs`](https://github.com/oxc-project/tsrs), TypeScript 7) — no LLM-as-a-judge, no flaky review comments, byte-identical output on every run. Every finding gives your agent (or developer) the exact proof (`= evidence:`), the concrete refactor (`= fix:`), and the escape hatch (`= legit if:`).

```text
error[overwide-contract]: `user` of `greet` admits `null` or `undefined`, but no call passes either
  --> src/users.ts:14:23
   |
14 | export function greet(user: User | null, punctuation?: string): string {
   |                       ^^^^^^^^^^^^^^^^^
   = evidence: 2 calls, tests included, pass a value whose type rules out `null` and `undefined`: src/main.ts:5:13, src/main.ts:5:30
   = evidence: `greet` is not passed around as a value and is not reachable from an entry point
   = evidence: these checks of `user` are then dead: src/users.ts:15:7, src/users.ts:16:16
   = fix: remove `null` and `undefined` from the type of `user`, and remove the checks
   = legit if: callers outside the project leave it out; then export `greet` from an entry point

1 finding in 1 file
```

---

## Install & Usage

> Writing code with an AI agent? Install the [OneMoreLint agent plugin](#agent-plugin) and run `/onemorelint:setup`: it sets tsuka up for you, and the agent then fixes what tsuka finds after every change.

### 1. Run directly with `npx` (recommended)

No Rust toolchain required — `@onemorelint/tsuka` ships prebuilt native binaries for macOS (arm64, x64), Linux (x64, arm64 glibc), and Windows (x64):

```bash
# Run immediately in any TypeScript project
npx @onemorelint/tsuka check

# Or install globally / as a devDependency
npm install -D @onemorelint/tsuka
npx tsuka check
```

<details>
<summary><strong>Other install methods (Cargo, GitHub Releases, source)</strong></summary>

**Prebuilt binaries:** Download the standalone binary for your platform from [GitHub Releases](https://github.com/OneMoreLint/tsuka/releases).

**Cargo** (`rustup` automatically picks up the toolchain pinned in [`rust-toolchain.toml`](rust-toolchain.toml)):

```bash
cargo install --git https://github.com/OneMoreLint/tsuka tsuka
```

**From source:**

```bash
git clone https://github.com/OneMoreLint/tsuka.git
cd tsuka
cargo install --path crates/tsuka
```

</details>

### 2. Common commands

Point `tsuka` at any directory with a `tsconfig.json` (defaults to `.`):

```bash
# Lint the current project
npx @onemorelint/tsuka check

# Lint a specific repo or monorepo package
tsuka check path/to/project

# Run one profile, or exactly the rules you name
tsuka check . --profile slop
tsuka check . --only pass-through,semantic-clone

# Skip specific rules
tsuka check . --ignore time-in-test,module-cycle

# Machine-readable JSON output, or SARIF for GitHub code scanning
tsuka check . --format json
tsuka check . --format sarif > tsuka.sarif

# Accept today's findings and report only new ones
tsuka check . --write-baseline tsuka-baseline.json
tsuka check . --baseline tsuka-baseline.json

# Make the mechanical fixes tsuka can make by itself, then count what is left
tsuka fix
tsuka fix --only overwide-contract --dry-run

# Keep ANSI colors when piping to a pager
tsuka check . --color always | less -R
```

`tsuka` exits with **`0`** when clean, **`1`** when findings are reported, and **`2`** on errors — ready for CI and coding-agent loops out of the box.

### 3. Let `tsuka fix` make the mechanical fixes

`tsuka fix` runs the selected rules (with the same `--only`, `--ignore`, `--profile`, `--baseline`, and `tsuka.toml` settings as `check`) and makes the edits their findings ask for where the change is mechanical:

- **`overwide-contract`**: removes `?` and strips `null` / `undefined` from explicit parameter and return unions (`User | null` → `User`), and cleans up the dead null handling on un-reassigned parameters (`x?.y` → `x.y`, `x?.[k]` → `x[k]`, `x?.()` → `x()`, `x ?? fallback` → `x`, `x!` → `x`, and `if (x == null) ...` without an `else`).
- **`write-only-state`**: removes write-only class fields (not constructor parameter properties) and single-declarator exported `let`/`var` variables together with their write statements, when every initializer and assigned value is pure (no calls or side effects).
- **`unused-contract-member`**: removes unused members from interfaces (and from implementing classes when nothing uses them directly either), and deletes completely unused interfaces that are referenced only in `implements` clauses along with their `implements` entries, imports, and files left with no code.
- **`invariant-argument`**: removes redundant parameter defaults (`unit: string = "ms"` → `unit: string`) when every call passes a non-`undefined` value and the parameter has an explicit type annotation.
- **`pass-through`**: turns public wrappers into direct re-exports (`export { compute as calculate };`), and inlines and removes internal wrappers whose references all stay in the same file.
- **Unused suppressions**: removes `// tsuka-ignore[...]` and `// tsuka-ignore-file[...]` comments that silence nothing when every rule they name ran.

Every candidate set of edits is type-checked in memory with `tsrs` against the project's `tsconfig.json`. Any fix that introduces a TypeScript error is bisected out and listed with the compiler error, while the remaining fixes are kept. `tsuka fix` refuses to run on uncommitted git changes or untracked directories unless `--allow-dirty` is passed, and `--dry-run` reports what would change without touching any file on disk.

```text
tsuka: fixed 5 findings in 2 files
      3  overwide-contract
      2  write-only-state
tsuka: removed 1 unused suppression
tsuka: 2 findings left that tsuka could not fix by itself; `tsuka check` lists them
      1  pass-through
      1  write-only-state
```

---

## Why *tsuka*?

**Tsuka** (*柄*) is the hilt of a katana — the narrow grip where your hand meets the steel. All the weight, balance, and geometry live inside the blade; the handle exposes only what you need to hold it.

Good software follows the same principle (*deep modules, narrow interfaces*). Codebases bloat — especially under rapid iteration and coding agents — when the grip grows wider than the blade:

- one-line wrappers that forward every argument without adding a boundary,
- optional or nullable parameters that every caller already passes non-null,
- interfaces and abstract classes written for a single concrete class,
- type parameters fixed to the same concrete type at every call site,
- helper functions copy-pasted across files with renamed locals.

### How it fits your stack

| Tool | What it owns |
|---|---|
| **Oxlint / Biome / ESLint** | Per-file syntax, style, and local type checks |
| **Knip** | Unused files, exports, dependencies, and dead code |
| **tsuka** | Whole-program contract design, hollow layers, semantic clones, state leaks, and flaky test clocks |

If a check can be written per-file without cross-file types or a closed world, `tsuka` leaves it to Oxlint, Biome, ESLint, or Knip.

### Core guarantees

- **100% deterministic, zero LLM guesswork.** Built on `tsrs` (TypeScript 7) in Rust using ordered structures only — byte-identical findings across 1 or N threads, analyzing 8.4M+ LOC across 19 repositories in ~12 seconds.
- **Agent-ready diagnostics.** Every finding prints the exact code span, full `= evidence:`, a concrete `= fix:`, and a `= legit if:` escape hatch so coding agents fix the underlying architecture instead of silencing warnings.
- **Closed-world aware.** Reads `package.json` (`exports`, `main`, `module`, `types`, including monorepo workspace packages) so public library APIs are never flagged as internal slop.
- **Tests count as variation.** If a test passes a different value or mocks an interface, `tsuka` recognizes the seam and stays silent.

---

## Rules

All 17 rules cover whole-program structural and semantic issues (with the 12 core rules validated across **41 real-world TypeScript repositories** and the newest checks starting in `experimental` for corpus tuning). Rules that produced noise on real TypeScript were retired rather than shipped.

Every rule belongs to a profile, and all of them run by default. `--profile slop` runs only the four rules with the highest precision on agent-written code. `architecture` covers module and state structure, which is sometimes disputable on idiomatic code, and `experimental` holds the rules still being tuned. Each rule has a page under [`docs/rules/`](docs/rules/) with an example and the cases it leaves alone.

| Category | Rule | Profile | What it catches |
|---|---|---|---|
| **Hollow layers** | [`pass-through`](docs/rules/pass-through.md) | slop | Module-level functions that forward all parameters unchanged to another function with identical types (`A → B → C` reported once). |
| | [`pass-through-layer`](docs/rules/pass-through-layer.md) | experimental | Concrete classes where `>= 70%` of public instance methods (`>= 3`) just forward unchanged to a single internal dependency field. |
| | [`fake-implementation`](docs/rules/fake-implementation.md) | experimental | Reachable production functions or methods that return a constant or do nothing under a placeholder comment (`TODO`, `for now`, `in a real implementation`, etc.). |
| | [`single-impl-abstraction`](docs/rules/single-impl-abstraction.md) | architecture | Internal interfaces or abstract classes with one implementation, no test doubles/mocks, and no dependency-inversion cycle. |
| **Overwide interfaces** | [`invariant-argument`](docs/rules/invariant-argument.md) | experimental | Parameters given the same constant in every call (`>= 2`), optional/defaulted parameters never passed (`>= 2`), or defaults overridden by every call. |
| | [`overwide-contract`](docs/rules/overwide-contract.md) | slop | Explicit `?` / `\| null` / `\| undefined` parameters never passed nullish (with dead checks listed), or nullable return types that never return nullish. |
| | [`speculative-generic`](docs/rules/speculative-generic.md) | experimental | Constrained, defaulted, or explicitly instantiated type parameters resolved to the same type everywhere (`>= 3` uses). |
| | [`unused-contract-member`](docs/rules/unused-contract-member.md) | experimental | Interface members never accessed through the interface (or a union of its implementers). |
| | [`undistinguished-error`](docs/rules/undistinguished-error.md) | slop | Internal `Error` subclasses never distinguished via `instanceof`, `name`, type references, or read fields (own or inherited). |
| | [`stringly-matched-error`](docs/rules/stringly-matched-error.md) | experimental | Production `catch` / `.catch` branches that distinguish errors thrown by project code by matching `err.message` text instead of error classes or codes. |
| **Duplication** | [`semantic-clone`](docs/rules/semantic-clone.md) | slop | Functions or methods with identical normalized bodies after alpha-renaming locals and resolving free names to their real declarations. |
| **State & layers** | [`field-leak`](docs/rules/field-leak.md) | architecture | Class fields mutated from another module (directly or via an exposed collection getter), or exported mutable objects changed across modules. Reading is never a leak. |
| | [`write-only-state`](docs/rules/write-only-state.md) | experimental | Class fields or exported module variables written but never read. |
| | [`inert-config-field`](docs/rules/inert-config-field.md) | experimental | Fields on loaded internal configuration types (interfaces, type aliases, classes, or `z.object` schemas) that no production code ever reads. |
| | [`module-cycle`](docs/rules/module-cycle.md) | architecture | Static runtime import cycles between files or sibling directories (seeing through barrels; ignoring `import type`, dynamic `import()`, and instance accesses). |
| **Async safety** | [`blocking-in-async`](docs/rules/blocking-in-async.md) | experimental | `async` functions or methods that call blocking Node.js APIs (`readFileSync`, `execSync`, `pbkdf2Sync`, `zlib.*Sync`, `Atomics.wait`) directly or through synchronous helpers across files. |
| **Tests** | [`time-in-test`](docs/rules/time-in-test.md) | experimental | Unit tests using real sleeps (`setTimeout` / `setInterval` with delay > 0) or wall-clock checks (`Date.now()`, `process.hrtime()`) without fake timers. |

<details>
<summary><strong>When rules stay silent (built-in noise guards)</strong></summary>

- **Public APIs:** Symbols reachable from `package.json` entry points (`exports`, `main`, `module`, `types`, `typings`) — including members of exported namespaces and workspace packages in monorepos — are never given closed-world findings. CLI-only `bin` shims do not mark an application's exports public.
- **Non-production files:** Generated/vendored files (`@generated`, `@ts-nocheck`, `vendor/`, `third_party/`, `generated/`) and support files (Storybook `*.stories.*`, `fixtures/`, `mocks/`, `test-helpers/`, `bench/`, `examples/`, `*.e2e.*`) are excluded from production findings.
- **`invariant-argument`:** Skips `default-never-used` when any call passes a `T | undefined` value or the default is `{}`/`[]`; skips runtime/ambient DI defaults (`Date.now()`, `process.env`, service singletons, optional/`= {}` DI bags with function/module fields); skips `_`-prefixed placeholders in `never-passed`.
- **`overwide-contract`:** Accounts for unchecked index access (`map[k]`), non-tuple array destructuring (`const [row] = await db.select()`), optional chains, and `as` assertions when `noUncheckedIndexedAccess` is off; ignores named aliases like `ReactNode`; requires `>= 1` production call.
- **`pass-through`:** Skips nested local closures (`useEffect`, DOM event listeners), deprecated wrappers, `new` factories passed as callback values, typed specializations of generic functions (`useAppDispatch = () => useDispatch<AppDispatch>()`), and `*ForTesting` seams called only in tests.
- **`pass-through-layer`:** Skips abstract/decorated classes, external dependency wrappers, public facades over internal targets, interface/base-class adapters (`inherited`/`override`), generic specializations, and methods passing extra context arguments.
- **`fake-implementation`:** Requires both a trivial constant/empty body and a placeholder comment; skips deliberate no-op comments, stand-in names (`Fake*`, `Mock*`, `Stub*`, `Noop*`, `InMemory*`), functions that throw, and uncalled or test-only stubs.
- **`inert-config-field`:** Only flags types loaded in production (strong config parsers or config-named types); skips public exports, whole-read/serialized objects, destructured and string-literal bracket reads, `@deprecated` fields, and `_`/`$`-prefixed fields.
- **`stringly-matched-error`:** Only fires when a reachable project `throw` (up to 6 hops) actually produces text matching the checked literal; skips external library errors, `instanceof`/`code`/`name` checks, logging-only handlers, and test files.
- **`blocking-in-async`:** Only checks known blocking `.d.ts` Node/runtime APIs (excluding `existsSync` and user `*Sync` functions); skips CLI-only packages (`"bin"` without server deps), `scripts/`/`bin/`/`cli/`/`*.config.*` paths, `worker_threads`, and sync-only functions.
- **`speculative-generic`:** Leaves unconstrained, non-defaulted inferred utilities (`withLock<T>`, `mapIterable<T, U>`) alone; requires `>= 1` production use.
- **`semantic-clone`:** Hashes `TypePredicate` target types so distinct type guards (`x is A` vs `x is B`) never collide; prefers exported keepers and tailors fix advice for class/object methods.
- **`field-leak`:** Treats a module file as the encapsulation boundary (companion classes and factories in the same file are allowed), requires the class to read the field, and allows `_`-prefixed friend fields written within the same directory.
- **`time-in-test`:** Skips helper files without `it`/`test`, E2E suites, `spyOn(Date, "now")` / `setSystemTime`, hang timeout guards (`abort`/`kill`/`reject`/`throw` or `Promise.race`), fixture dates (`new Date(Date.now() ± ...)`), object-literal timestamps (`{ ts: Date.now() }`), unique string IDs, and wide offsets (`>= 10_000` ms).

</details>

---

## CLI Reference

```text
usage: tsuka check [<project>] [--format text|json|sarif] [--color auto|always|never]
                   [--profile <profile>] [--only <rule>,...] [--ignore <rule>,...]
                   [--baseline <file>] [--write-baseline <file>]
       tsuka fix [<project>] [--dry-run] [--allow-dirty]
                 [--profile <profile>] [--only <rule>,...] [--ignore <rule>,...]
                 [--baseline <file>]
       tsuka --help | --version
```

| Flag | Values | Default | Notes |
|---|---|---|---|
| `--format` | `text`, `json`, `sarif` | `text` | `check` only: `text` renders source snippets and carets; `json` is the contract below; `sarif` is SARIF 2.1.0 for code scanning |
| `--color` | `auto`, `always`, `never` | `auto` | `check` only: `auto` enables ANSI color only in a TTY and respects [`NO_COLOR`](https://no-color.org/) |
| `--profile` | `slop`, `architecture`, `experimental`, `all` | `all` | Runs the rules of one profile |
| `--only` | comma-separated rules | none | Runs exactly these rules, whatever the profile |
| `--ignore` | comma-separated rules | none | Skips these rules |
| `--baseline` | file | none | Hides the findings recorded in the file (and leaves them untouched in `fix`) |
| `--write-baseline` | file | none | `check` only: records the current findings in the file and exits with `0` |
| `--dry-run` | flag | off | `fix` only: reports what would change without modifying any files on disk |
| `--allow-dirty` | flag | off | `fix` only: runs even when git reports uncommitted changes or does not track `<project>` |

`--only` and `--ignore` can be repeated. `tsuka --help` lists every rule with its profile.

### Configuration

`tsuka.toml` in the project directory sets the same choices for everyone who runs `tsuka` there. Flags win over the file: `--profile` sets its `only` aside, and `--only` its `ignore`. An unknown key, profile or rule is an error.

```toml
profile = "slop"                  # slop, architecture, experimental or all (the default)
# only = ["pass-through"]         # run exactly these rules
ignore = ["time-in-test"]
exclude_paths = ["src/legacy/**"] # leave findings in these files out; `*` and `?` stay in one directory, `**` spans many

[rules.module-cycle]
enabled = true                    # add a rule to the profile, or drop one with `false`
```

### Suppressing a finding

When the `legit if:` line of a finding applies, keep the code and say why in a comment:

```ts
// tsuka-ignore[pass-through]: the hook pins the store type for every component
export const useAppDispatch = () => useDispatch<AppDispatch>();

const cache = createCache(64); // tsuka-ignore[pass-through]: tests swap the factory
```

The comment covers the next line of code (past blank lines, other comments and decorator lines), or its own line when it follows code. `// tsuka-ignore-file[<rule>]: <reason>` covers the whole file, and one comment can name several rules: `tsuka-ignore[pass-through, semantic-clone]`. The reason is required. `tsuka` ignores a comment without one, or with an unknown rule, and prints a note. It also notes a comment that silences nothing while its rule runs, so stale suppressions do not pile up. Notes never change the exit code.

### Baseline

`--write-baseline tsuka-baseline.json` records the current findings, and `--baseline tsuka-baseline.json` hides them on later runs, so a legacy project can adopt `tsuka` and fail only on new findings. A finding is recorded by its fingerprint, a hash of the rule and the declaration it is about (`src/api.ts#fetchUser(retries)`). Line numbers are not part of it, so edits elsewhere in the file keep the finding baselined. Suppressed findings are not written to the baseline.

### JSON output

`--format json` prints one object. `schema_version` changes only when a field changes meaning or goes away.

```json
{
  "schema_version": 1,
  "tool": { "name": "tsuka", "version": "0.1.2" },
  "count": 1,
  "suppressed": 0,
  "baselined": 0,
  "findings": [
    {
      "rule": "pass-through",
      "severity": "error",
      "profile": "slop",
      "category": "Hollow layers",
      "fingerprint": "57f923f466ff7de1",
      "message": "`loadUser` only passes its arguments on: loadUser → getUser → findUser",
      "location": { "file": "src/service.ts", "line": 7, "column": 14, "end_line": 7, "end_column": 22 },
      "evidence": ["parameter and return types are identical to those of `findUser`", "callers: src/main.ts:3:1"],
      "fixable": false,
      "fix": "call `findUser` directly and remove `loadUser`, `getUser`",
      "legit_if": "callers must not depend on `findUser` directly, for example because it belongs to another layer",
      "suppress": "// tsuka-ignore[pass-through]: <reason>",
      "docs_url": "https://github.com/OneMoreLint/tsuka/blob/main/docs/rules/pass-through.md"
    }
  ],
  "notes": []
}
```

Lines and columns are 1-based, columns count UTF-16 code units, and `end_column` is the column after the node. A note has a `message` and a `location`.

### GitHub code scanning

```yaml
- run: npx @onemorelint/tsuka check --format sarif > tsuka.sarif || true
- uses: github/codeql-action/upload-sarif@v3
  with:
    sarif_file: tsuka.sarif
```

Each result carries the finding's fingerprint as `partialFingerprints["tsuka/v1"]`, so code scanning keeps tracking an alert when the lines around it move.

---

## Using with coding agents

`tsuka` is designed to sit inside an agent's verification loop right next to `tsc` and tests. When piped (non-TTY), it strips ANSI escapes and keeps compact source snippets. Agents that parse output should use `--format json`: every finding carries `evidence`, `fix`, `legit_if`, the `suppress` comment to use when `legit_if` holds, and a `docs_url`, so the agent can fix the structure instead of guessing.

### Agent plugin

If agents write your code, install the [OneMoreLint agent plugin](https://github.com/OneMoreLint/agent-plugins) next to tsuka. It works in Claude Code, Codex and Antigravity, and one install covers tsuka, korsai and kotachi:

```bash
# Claude Code
claude plugin install onemorelint --marketplace OneMoreLint/agent-plugins
# Codex
codex plugin marketplace add OneMoreLint/agent-plugins && codex plugin add onemorelint@onemorelint
# Antigravity
agy plugin install https://github.com/OneMoreLint/agent-plugins
```

- `/onemorelint:setup` adds tsuka to the project as a dev dependency, with the package manager that your lockfile names, and runs it once. Run it again later to update.
- After the agent changes TypeScript code, the plugin's `lint` skill runs tsuka, makes the change that each finding's `fix` names, and suppresses a finding only when its `legit_if` holds, with a reason. When it cannot tell, it asks you. When a finding is wrong, it says why in the suppression and offers to report the false positive. It never moves findings into a baseline or turns rules off in `tsuka.toml` unless you ask.

Antigravity uses the same `/onemorelint:setup` and `/onemorelint:lint`. In Codex, type `$` instead of `/`: `$onemorelint:setup`, `$onemorelint:lint`.

### Without the plugin

Drop this into your `AGENTS.md` or `CLAUDE.md`:

```markdown
After TypeScript changes, run `npx @onemorelint/tsuka check --format json` and fix every finding as its `fix` says.
If its `legit_if` holds, keep the code and add `// tsuka-ignore[<rule>]: <reason>` above it; never suppress without a reason.
```

---

## Benchmarks & Corpus Validation

Validated across **41 real-world TypeScript repositories** — clean reference libraries (`zod`, `playwright`, `excalidraw`, `pixijs`, `got`, `ky`, `mobx`, `zustand`, `valibot`, `trpc`, `vite`, `vercel/ai`, `modelcontextprotocol/typescript-sdk`) and large coding-agent applications (`cline`, `continue`, `Roo-Code`, `stagehand`, `paperclip`, `t3code`, `claude-mem`, `gstack`, `nanoclaw`, `ruflo`):

- **Speed:** 8.4M+ LOC across 19 projects in **12.2s**; 22 held-out projects in **1.6s**.
- **Signal on 22 held-out repos:** **23 production findings** across 10 reference libraries vs **337 production findings** across 12 coding-agent apps.

---

## Development

Two crates:

- `crates/tsuka_semantic` — the only crate that imports `tsrs_*`. Loads `tsconfig.json` and workspace `package.json` manifests, extracts facts in parallel on the `tsrs` checker pool, and emits deterministic, pointer-free `ProgramFacts`.
- `crates/tsuka` — builds a deterministic index (`BTreeMap`/`BTreeSet` only; `HashMap`/`HashSet` are denied via Clippy), runs the 17 rules, and renders reports.

Every rule has a fixture project under `tests/fixtures/<rule>/reported/` plus `variants/*.edit` files proving each guard silences its target finding:

```bash
just check   # cargo fmt --check, cargo clippy --all-targets --locked -- -D warnings, cargo test --locked, korsai check .
```

CI runs the same steps. `korsai` is the sibling Rust linter: `brew install onemorelint/tap/korsai`.

Run `just bless` to update fixture snapshots after intentional output changes.

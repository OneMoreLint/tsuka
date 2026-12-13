<p align="center">
  <img src="assets/banner.png" alt="tsuka (柄) — Cut the slop. Keep the code." width="760" />
</p>

<p align="center">
  <strong>Deterministic TypeScript linter against AI slop — whole-program semantic analysis in Rust for coding agents and teams.</strong>
</p>

<p align="center">
  <a href="#install--usage">Install &amp; Usage</a> &nbsp;·&nbsp;
  <a href="#why-tsuka">Why tsuka?</a> &nbsp;·&nbsp;
  <a href="#rules">Rules (12)</a> &nbsp;·&nbsp;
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

# Skip specific rules
tsuka check . --ignore time-in-test,module-cycle

# Machine-readable JSON output
tsuka check . --format json

# Keep ANSI colors when piping to a pager
tsuka check . --color always | less -R
```

`tsuka` exits with **`0`** when clean, **`1`** when findings are reported, and **`2`** on errors — ready for CI and coding-agent loops out of the box.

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

All 12 rules were tuned and validated across **41 real-world TypeScript repositories** (well-known open-source libraries alongside large agent-written codebases). Rules that produced noise on real TypeScript were retired rather than shipped.

| Category | Rule | What it catches |
|---|---|---|
| **Hollow layers** | `pass-through` | Module-level functions that forward all parameters unchanged to another function with identical types (`A → B → C` reported once). |
| | `single-impl-abstraction` | Internal interfaces or abstract classes with one implementation, no test doubles/mocks, and no dependency-inversion cycle. |
| **Overwide interfaces** | `invariant-argument` | Parameters given the same constant in every call (`>= 2`), optional/defaulted parameters never passed (`>= 2`), or defaults overridden by every call. |
| | `overwide-contract` | Explicit `?` / `\| null` / `\| undefined` parameters never passed nullish (with dead checks listed), or nullable return types that never return nullish. |
| | `speculative-generic` | Constrained, defaulted, or explicitly instantiated type parameters resolved to the same type everywhere (`>= 3` uses). |
| | `unused-contract-member` | Interface members never accessed through the interface (or a union of its implementers). |
| | `undistinguished-error` | Internal `Error` subclasses never distinguished via `instanceof`, `name`, type references, or read fields (own or inherited). |
| **Duplication** | `semantic-clone` | Functions or methods with identical normalized bodies after alpha-renaming locals and resolving free names to their real declarations. |
| **State & layers** | `field-leak` | Class fields mutated from another module (directly or via an exposed collection getter), or exported mutable objects changed across modules. Reading is never a leak. |
| | `write-only-state` | Class fields or exported module variables written but never read. |
| | `module-cycle` | Static runtime import cycles between files or sibling directories (seeing through barrels; ignoring `import type`, dynamic `import()`, and instance accesses). |
| **Tests** | `time-in-test` | Unit tests using real sleeps (`setTimeout` / `setInterval` with delay > 0) or wall-clock checks (`Date.now()`, `process.hrtime()`) without fake timers. |

<details>
<summary><strong>When rules stay silent (built-in noise guards)</strong></summary>

- **Public APIs:** Symbols reachable from `package.json` entry points (`exports`, `main`, `module`, `types`, `typings`) — including members of exported namespaces and workspace packages in monorepos — are never given closed-world findings. CLI-only `bin` shims do not mark an application's exports public.
- **Non-production files:** Generated/vendored files (`@generated`, `@ts-nocheck`, `vendor/`, `third_party/`, `generated/`) and support files (Storybook `*.stories.*`, `fixtures/`, `mocks/`, `test-helpers/`, `bench/`, `examples/`, `*.e2e.*`) are excluded from production findings.
- **`invariant-argument`:** Skips `default-never-used` when any call passes a `T | undefined` value or the default is `{}`/`[]`; skips runtime/ambient DI defaults (`Date.now()`, `process.env`, service singletons, optional/`= {}` DI bags with function/module fields); skips `_`-prefixed placeholders in `never-passed`.
- **`overwide-contract`:** Accounts for unchecked index access (`map[k]`), non-tuple array destructuring (`const [row] = await db.select()`), optional chains, and `as` assertions when `noUncheckedIndexedAccess` is off; ignores named aliases like `ReactNode`; requires `>= 1` production call.
- **`pass-through`:** Skips nested local closures (`useEffect`, DOM event listeners), deprecated wrappers, `new` factories passed as callback values, typed specializations of generic functions (`useAppDispatch = () => useDispatch<AppDispatch>()`), and `*ForTesting` seams called only in tests.
- **`speculative-generic`:** Leaves unconstrained, non-defaulted inferred utilities (`withLock<T>`, `mapIterable<T, U>`) alone; requires `>= 1` production use.
- **`semantic-clone`:** Hashes `TypePredicate` target types so distinct type guards (`x is A` vs `x is B`) never collide; prefers exported keepers and tailors fix advice for class/object methods.
- **`field-leak`:** Treats a module file as the encapsulation boundary (companion classes and factories in the same file are allowed), requires the class to read the field, and allows `_`-prefixed friend fields written within the same directory.
- **`time-in-test`:** Skips helper files without `it`/`test`, E2E suites, `spyOn(Date, "now")` / `setSystemTime`, hang timeout guards (`abort`/`kill`/`reject`/`throw` or `Promise.race`), fixture dates (`new Date(Date.now() ± ...)`), object-literal timestamps (`{ ts: Date.now() }`), unique string IDs, and wide offsets (`>= 10_000` ms).

</details>

---

## CLI Reference

```text
usage: tsuka check [<project>] [--format text|json] [--color auto|always|never] [--ignore <rule>[,<rule>...]]
       tsuka --help | --version
```

| Flag | Values | Default | Notes |
|---|---|---|---|
| `--format` | `text`, `json` | `text` | `text` renders source snippets and carets; `json` outputs structured findings |
| `--color` | `auto`, `always`, `never` | `auto` | `auto` enables ANSI color only in a TTY and respects [`NO_COLOR`](https://no-color.org/) |
| `--ignore` | comma-separated rules | none | Skip one or more rules by name |

### Using with coding agents

`tsuka` is designed to sit inside an agent's verification loop right next to `tsc` and tests. When piped (non-TTY), it automatically strips ANSI escapes while keeping compact source snippets — or emits structured JSON with `--format json`. Because every finding carries `= evidence:`, `= fix:`, and `= legit if:`, agents fix the structural issue instead of adding suppressions.

Drop this line into your `AGENTS.md` or `CLAUDE.md`:

```markdown
After TypeScript changes, run `npx @onemorelint/tsuka check` and resolve structural findings (or verify `= legit if:` applies).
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
- `crates/tsuka` — builds a deterministic index (`BTreeMap`/`BTreeSet` only; `HashMap`/`HashSet` are denied via Clippy), runs the 12 rules, and renders reports.

Every rule has a fixture project under `tests/fixtures/<rule>/reported/` plus `variants/*.edit` files proving each guard silences its target finding:

```bash
just check   # cargo fmt --check, cargo clippy --all-targets --locked -- -D warnings, cargo test --locked, korsai check .
```

CI runs the same steps. `korsai` is the sibling Rust linter: `brew install onemorelint/tap/korsai`.

Run `just bless` to update fixture snapshots after intentional output changes.

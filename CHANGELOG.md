# Changelog

All notable changes to `tsuka` are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the project uses
[Semantic Versioning](https://semver.org/).

## [Unreleased]

## [0.2.0] - 2026-12-13

### Added

- Inline suppressions with a required reason: `// tsuka-ignore[<rule>]: <reason>` silences the finding on the next line of code (or on its own line after code), and `// tsuka-ignore-file[<rule>]: <reason>` silences the rule in the whole file. A comment without a reason or with an unknown rule is ignored with a note, and so is one that no longer silences anything.
- `--baseline <file>` hides the findings recorded by `--write-baseline <file>`. Findings are matched by a fingerprint of the rule and the declaration, not by line, so edits elsewhere in a file keep them baselined.
- Rule profiles: `--profile slop|architecture|experimental|all` and `--only <rule>,...`. Every rule still runs by default.
- `tsuka.toml` in the project directory sets `profile`, `only`, `ignore`, `exclude_paths` and `[rules.<rule>] enabled`. Unknown keys, profiles and rules are errors.
- `--format sarif` writes SARIF 2.1.0 for GitHub code scanning, with stable fingerprints.
- A documentation page for every rule under `docs/rules/`, linked from JSON and SARIF output.

### Changed

- `--format json` prints a versioned object instead of a bare array: `schema_version`, `tool`, `count`, `suppressed`, `baselined`, `findings` and `notes`. Each finding adds `severity`, `profile`, `category`, `fingerprint`, `suppress` (the comment that silences it) and `docs_url`, and its position moves from `at` to `location`, which now includes `end_line` and `end_column`.
- Rules outside the `slop` profile report as `warning[<rule>]` in the text output. Any finding still exits with `1`.
- The text output ends with a summary line when there are no findings too, with the suppressed and baselined counts.

## [0.1.2] - 2026-12-13

### Fixed

- Windows path matching: normalize `canonicalize()` paths (stripping `\\?\` / `\\?\UNC\` verbatim prefixes and backslashes) and handle `/` roots so `tsuka` finds project sources on Windows.
- Prevent potential stack overflow in nullish-expression tracing (`hidden_nullish`) on self- or mutually-referential local initializers.
- Prevent panics on non-identifier `new` targets (e.g. `export const x = new ns.Client()`), computed `Error` properties (`[Symbol.toStringTag]`), error-recovered zero-length AST spans in `source_text`, and empty `CaseClause` expressions.
- `overwide-contract`: `left ?? right` and `left || right` no longer treat a nullish `left` as making the whole expression nullish when `right` is non-nullish.
- `semantic-clone`: hash prefix/postfix unary operators (`!x` vs `-x`) and delimit child lists (`f(g(a), b)` vs `f(g(a, b))`) so distinct expressions do not collide.
- `pass-through`: stop forwarding chains at public exports and value-used `new` factories rather than suggesting their removal, and ignore mutual forwarding cycles.
- `unused-contract-member`: inspect single-implementation dependency-inversion ports (which `single-impl-abstraction` intentionally keeps) and avoid double-counting getter/setter pairs or method overloads on a single class.
- `speculative-generic`: match generic arrow/function-expression declarations (`const id = <T>(x: T) => x`) and namespace-qualified generic references (`ns.Box<T>`, `extends ns.Base<T>`).
- Resolve overloaded function calls to the implementation declaration rather than the first overload signature.
- `pass-through`: typed specializations of generic functions, such as `useAppDispatch = () => useDispatch<AppDispatch>()` or a `useAppSelector` that pins the state type, are no longer reported as hollow wrappers.
- Functions, classes and variables inside a namespace that an entry point exports now count as public API, so closed-world rules leave them alone.
- `write-only-state`, `unused-contract-member`, `undistinguished-error`: objects handed to code outside the project inside an array, tuple, `Map`, `Set`, promise or union (`res.json(users)` with `users: UserDto[]`) now count as read in full.
- A project that sits inside a `node_modules` directory is no longer rejected as having no source files.
- `tsuka check | head` and other readers that close the pipe early no longer make `tsuka` panic.
- Deeply nested code, such as a generated string built from thousands of `+` terms, no longer crashes `tsuka` with a stack overflow: analysis runs on a thread with the 512 MiB stack that `tsrs` expects.

## [0.1.1] - 2026-12-12

### Fixed

- `field-leak`: writes to a value typed via a mapped type (`{ [K in keyof typeof shape]: ... }`, `z.infer`, `Partial<T>`) or `typeof obj` are no longer reported as mutations of the exported `const` object or class they were derived from.
- `write-only-state`: writes through mapped-type receivers (`Partial<C>`) are no longer counted as writes to the underlying class field.

### Changed

- Keep symbol tables in release binaries (removed `strip = true`) so crash backtraces stay readable.

## [0.1.0] - 2026-12-12

### Added

- Whole-program semantic linter for TypeScript built in Rust on top of `tsrs` (TypeScript 7), with byte-identical deterministic output across single- and multi-threaded runs.
- 12 corpus-validated rules targeting structural and AI-generated slop:
  - Hollow layers: `pass-through`, `single-impl-abstraction`.
  - Overwide interfaces: `invariant-argument`, `overwide-contract`, `speculative-generic`, `unused-contract-member`, `undistinguished-error`.
  - Duplication: `semantic-clone`.
  - State and layers: `field-leak`, `write-only-state`, `module-cycle`.
  - Tests: `time-in-test`.
- Pretty terminal reporter (`--format text`, `--color auto|always|never`, `NO_COLOR`-aware) showing source snippets, caret underlines, `= evidence:`, `= fix:`, and `= legit if:` escape hatches, alongside machine-readable `--format json`.
- Closed-world public-API awareness reading `package.json` entry points (`exports`, `main`, `module`, `types`, `typings`) across single packages and monorepo workspaces.
- Prebuilt native binaries via `@onemorelint/tsuka` on npm (`npx @onemorelint/tsuka check`) and GitHub Releases for macOS (arm64, x64), Linux (x64, arm64 glibc), and Windows (x64).

[unreleased]: https://github.com/OneMoreLint/tsuka/compare/v0.2.0...HEAD
[0.2.0]: https://github.com/OneMoreLint/tsuka/compare/v0.1.2...v0.2.0
[0.1.2]: https://github.com/OneMoreLint/tsuka/compare/v0.1.1...v0.1.2
[0.1.1]: https://github.com/OneMoreLint/tsuka/compare/v0.1.0...v0.1.1
[0.1.0]: https://github.com/OneMoreLint/tsuka/releases/tag/v0.1.0

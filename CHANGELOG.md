# Changelog

All notable changes to `tsuka` are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the project uses
[Semantic Versioning](https://semver.org/).

## [Unreleased]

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

[unreleased]: https://github.com/OneMoreLint/tsuka/compare/v0.1.1...HEAD
[0.1.1]: https://github.com/OneMoreLint/tsuka/compare/v0.1.0...v0.1.1
[0.1.0]: https://github.com/OneMoreLint/tsuka/releases/tag/v0.1.0

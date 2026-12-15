# blocking-in-async

**Profile:** experimental · **Severity:** warning · **Category:** Async safety

Async functions that call blocking Node.js APIs directly or through synchronous helpers.

An `async` function or method that calls a known blocking Node.js or runtime API (`fs.readFileSync`, `fs.writeFileSync`, `child_process.execSync`, `crypto.pbkdf2Sync`, `zlib.gzipSync`, `Atomics.wait`, etc.) — either directly or transitively through synchronous project helpers across files (up to 4 hops). Blocking calls inside async code stall the entire Node.js event loop for every concurrent request.

```text
warning[blocking-in-async]: sync `loadTemplate` blocks the event loop via `fs.readFileSync` when called from async code
  --> src/templates.ts:3:17
   |
 3 | export function loadTemplate(name: string): string {
   |                 ^^^^^^^^^^^^
   = evidence: reached from async callers: `handleRequest`
   = evidence: call chain: handleRequest → loadTemplate
   = evidence: src/templates.ts:4:10: `fs.readFileSync`
   = fix: make `loadTemplate` async and use the async equivalents (`fs.readFileSync` → `fs/promises.readFile`)
   = legit if: this runs once during startup or in a short-lived CLI script where blocking the event loop is fine
```

## When it stays silent

Each case has a variant in [`tests/fixtures/blocking-in-async/variants/`](../../tests/fixtures/blocking-in-async/variants/), an edit of the reported fixture that silences the finding:

- Switching to the async equivalent (`fs.promises.readFile`) does not block the event loop. (`async-equivalent`)
- CLI-only packages (`package.json` with `"bin"` and no server framework dependency) are skipped. (`cli-bin-package`, `cli-with-ws`)
- Files named `cli.*` are skipped as CLI entry code. (`cli-filename`)
- User-defined functions that happen to end in `Sync` (not declared in `.d.ts` Node/runtime libs) are not flagged. (`custom-sync`)
- Cheap metadata checks such as `fs.existsSync` are excluded from the blocking list. (`exists-sync`)
- Files under `scripts/`, `bin/`, `cli/`, or `*.config.*` are skipped. (`script-path`)
- Synchronous functions that are never called from an `async` function are not flagged. (`sync-only`)
- Files importing `node:worker_threads` / `worker_threads` run off the main event loop. (`worker-thread`)

Like every rule, it leaves out generated and vendored files and support code such as stories, fixtures and mocks.

## When the finding is wrong

Every finding ends with a `legit if:` line. If it applies, keep the code and say why next to it:

```ts
// tsuka-ignore[blocking-in-async]: <why the code stays>
```

The comment covers the next line of code, or its own line when it follows code. `// tsuka-ignore-file[blocking-in-async]: <why>` covers the whole file. tsuka ignores a comment without a reason and reports one that no longer silences anything.

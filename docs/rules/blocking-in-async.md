# blocking-in-async

**Profile:** experimental · **Severity:** warning · **Category:** Async safety

Catches `async` functions that call blocking Node.js or runtime APIs (`fs.readFileSync`, `fs.writeFileSync`, `child_process.execSync`, `crypto.pbkdf2Sync`, `zlib.*Sync`, `Atomics.wait`), directly or through synchronous helpers across files (up to 4 hops). Transitive findings are grouped on the blocking sync helper so one leaf does not spam every async caller.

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

- Async equivalents (`fs/promises.*`, `spawn`, `Atomics.waitAsync`) and cheap metadata checks like `fs.existsSync`.
- Synchronous functions never called from an `async` function, and project-defined `*Sync` functions not declared in `.d.ts` runtime libs.
- CLI-only packages (`package.json` with `"bin"` and no server framework dependency), `cli.*` files, `scripts/`/`bin/`/`cli/`/`*.config.*` paths, and `worker_threads` files.
- Generated, vendored, test, and support files. See [`tests/fixtures/blocking-in-async/variants/`](../../tests/fixtures/blocking-in-async/variants/).

## Suppressing

```ts
// tsuka-ignore[blocking-in-async]: runs once during server startup before accepting requests
```

Applies to the next code line (or inline after code); use `// tsuka-ignore-file[blocking-in-async]: <reason>` for the whole file. Stale suppressions are noted and removed by `tsuka fix`.

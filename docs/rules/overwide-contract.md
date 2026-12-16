# overwide-contract

**Profile:** slop · **Severity:** error · **Category:** Overwide interfaces · **Autofix:** yes · **Precision:** 80% (12/15)

Catches explicit `?`, `| null`, or `| undefined` parameters that no call (tests included) ever passes nullish — listing the dead null checks that follow — and nullable return types that never return `null` or `undefined`.

```text
error[overwide-contract]: `requireUser` declares `User | undefined`, but never returns `null` or `undefined`
  --> src/users.ts:8:42
   |
 8 | export function requireUser(id: string): User | undefined {
   |                                          ^^^^^^^^^^^^^^^^
   = evidence: every `return` gives a value whose type rules out `null` and `undefined`, and the end of the body is unreachable
   = evidence: `requireUser` is not reachable from an entry point
   = fix: remove `null` and `undefined` from the return type of `requireUser`, and the checks callers make on its result
   = legit if: a missing result is part of the contract and an implementation that returns one is planned
```

## Fixing automatically

`tsuka fix` strips `?`, `| null`, and `| undefined` from explicit parameter and return unions, and cleans up dead null handling on un-reassigned parameters (`?.`, `??`, `!`, and `if (x == null)` guards without `else`), verifying every batch in memory with `tsrs`.

## When it stays silent

- Calls that omit the argument or pass `null`/`undefined`/`any`/a generic type parameter, or unchecked index reads (`arr[i]`, `map[k]`, non-tuple array destructuring, `as` assertions) when `noUncheckedIndexedAccess` is off.
- `async` functions, named aliases like `ReactNode`, reachable function ends, parameters with defaults or identical constants (left to `invariant-argument`), and test-only functions.
- Functions exported from an entry point or passed around as callback values.
- Generated, vendored, and support files. See [`tests/fixtures/overwide-contract/variants/`](../../tests/fixtures/overwide-contract/variants/).

## Suppressing

```ts
// tsuka-ignore[overwide-contract]: future provider returns undefined on cache miss
```

Applies to the next code line (or inline after code); use `// tsuka-ignore-file[overwide-contract]: <reason>` for the whole file. Stale suppressions are noted and removed by `tsuka fix`.

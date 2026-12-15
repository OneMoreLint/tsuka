# overwide-contract

**Profile:** slop · **Severity:** error · **Category:** Overwide interfaces

Parameters that admit `null` or `undefined` no call passes, and nullable returns that never return either.

A parameter typed `T | null`, `T | undefined` or `param?` makes every reader handle a case that never happens when no call passes `null` or `undefined` or leaves the argument out. The finding lists the checks that the change makes dead. The rule also reports a function that declares a nullable return type but never returns `null` or `undefined`. Calls from tests count.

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

`tsuka fix` removes `?` and strips `null` / `undefined` from explicit parameter and return unions, and cleans up dead null handling on un-reassigned parameters (`x?.y` → `x.y`, `x?.[k]` → `x[k]`, `x?.()` → `x()`, `x ?? fallback` → `x`, `x!` → `x`, and `if (x == null) ...` without an `else`). Edits that introduce a TypeScript error are backed out automatically.

## When it stays silent

Each case has a variant in [`tests/fixtures/overwide-contract/variants/`](../../tests/fixtures/overwide-contract/variants/), an edit of the reported fixture that silences the finding:

- A named type alias that happens to include `undefined` (like `ReactNode`) is not an explicit nullable union. (`alias-return`)
- An argument of type `any` may be `null`. (`argument-is-any`)
- Array destructuring (`const [row] = rows`) may yield `undefined` at run time when `noUncheckedIndexedAccess` is off. (`array-destructure`)
- An async function is left alone. (`async`)
- A call leaves `punctuation` out. (`call-leaves-out`)
- A call passes `null`, so `user` must admit it. (`call-passes-null`)
- A parameter with a default value is left to invariant-argument. (`default-value`)
- An element of an array may be missing, whatever its type says. (`element-access`)
- The end of the body is reachable, so the function may return `undefined`. (`end-reachable`)
- Exported from an entry point, the functions have callers outside the project. (`entry-point`)
- Generated code is not checked. (`generated`)
- A value of a type parameter may be anything. (`generic-argument`)
- A local variable initialized from an unchecked record index may still be `undefined` at run time. (`local-record-index`)
- `greet` is passed around as a value, so its callers are not all known. (`passed-as-value`)
- A property read through an index signature may be missing, whatever its type says. (`record-property`)
- An assertion drops the `undefined` that the value may hold. (`returns-assertion`)
- An index into a record may be missing, whatever its type says. (`returns-record-index`)
- One branch returns `undefined`. (`returns-undefined`)
- Every call passes the same `punctuation`: invariant-argument reports that instead. (`same-argument`)
- A function called only in tests has no production contract to narrow. (`test-only`)

Like every rule, it leaves out generated and vendored files and support code such as stories, fixtures and mocks.

## When the finding is wrong

Every finding ends with a `legit if:` line. If it applies, keep the code and say why next to it:

```ts
// tsuka-ignore[overwide-contract]: <why the code stays>
```

The comment covers the next line of code, or its own line when it follows code. `// tsuka-ignore-file[overwide-contract]: <why>` covers the whole file. tsuka ignores a comment without a reason and reports one that no longer silences anything.

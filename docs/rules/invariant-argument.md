# invariant-argument

**Profile:** experimental · **Severity:** warning · **Category:** Overwide interfaces

Parameters that get the same value in every call, are never passed, or always override their default.

Agents add parameters for flexibility that no caller uses. The rule reports a parameter when every production call passes the same constant (two calls at least), when no call passes an optional or defaulted parameter, or when every call overrides the default. A test that passes another value counts as variation, so a parameter that exists for tests stays.

```text
warning[invariant-argument]: every call of `fetchUser` passes `3` as `retries`
  --> src/api.ts:4:39
   |
 4 | export function fetchUser(id: string, retries: number, verbose?: boolean): string {
   |                                       ^^^^^^^^^^^^^^^
   = evidence: production calls: src/page.ts:4:3, src/page.ts:5:3
   = evidence: tests do not vary it; `fetchUser` is not reachable from an entry point and is never used as a value
   = fix: remove `retries` and use `3` inside `fetchUser`
   = legit if: callers outside this project need other values; then export `fetchUser` from an entry point
```

## Fixing automatically

`tsuka fix` removes redundant parameter defaults (`unit: string = "ms"` → `unit: string`) when every call passes a non-`undefined` value and the parameter has an explicit type annotation. Invariant constant and never-passed parameters are left for a person.

## When it stays silent

Each case has a variant in [`tests/fixtures/invariant-argument/variants/`](../../tests/fixtures/invariant-argument/variants/), an edit of the reported fixture that silences the finding:

- A runtime or dependency-injection default (such as `Date.now()`) is a seam, not a dead constant. (`ambient-default`)
- The calls pass a value computed at run time, not a constant. (`computed`)
- A call leaves `unit` out, so its default is used. (`default-left-out`)
- An optional `= {}` parameter whose type holds injected functions is a dependency-injection seam. (`di-bag`)
- An empty `{}` options default is not flagged as unused when callers pass option objects. (`empty-options-default`)
- Exported from an entry point, the functions have callers outside the project. (`entry-point`)
- Passing a `string | undefined` expression may trigger the default at run time. (`maybe-undefined`)
- An entry point exports a namespace, so the functions in it have callers outside the project. (`namespace-export`)
- One call says nothing about the next one. (`one-call`)
- `fetchUser` is passed around as a value, so not every call is known. (`passed-as-value`)
- The calls pass the same object, which is state rather than a constant. (`shared-object`)
- A spread argument hides which value lands in which parameter. (`spread`)
- A test passes another value: the parameter is a seam for tests. (`test-varies`)
- An underscore-prefixed optional parameter is an intentionally unused signature placeholder. (`underscore-placeholder`)
- The calls pass different values. (`varies`)

Like every rule, it leaves out generated and vendored files and support code such as stories, fixtures and mocks.

## When the finding is wrong

Every finding ends with a `legit if:` line. If it applies, keep the code and say why next to it:

```ts
// tsuka-ignore[invariant-argument]: <why the code stays>
```

The comment covers the next line of code, or its own line when it follows code. `// tsuka-ignore-file[invariant-argument]: <why>` covers the whole file. tsuka ignores a comment without a reason and reports one that no longer silences anything.

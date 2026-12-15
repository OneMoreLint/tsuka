# pass-through

**Profile:** slop · **Severity:** error · **Category:** Hollow layers

Functions that forward their parameters unchanged to another function.

A function whose body only calls another function with its own parameters, unchanged, and whose parameter and return types match the target's exactly. Callers gain nothing from it. A chain of such wrappers (`A → B → C`) is reported once, at its head.

```text
error[pass-through]: `loadUser` only passes its arguments on: loadUser → getUser → findUser
  --> src/service.ts:7:14
   |
 7 | export const loadUser = (id: string): User => getUser(id);
   |              ^^^^^^^^
   = evidence: parameter and return types are identical to those of `findUser`
   = evidence: callers: src/main.ts:3:1
   = fix: call `findUser` directly and remove `loadUser`, `getUser`
   = legit if: callers must not depend on `findUser` directly, for example because it belongs to another layer
```

## Fixing automatically

`tsuka fix` turns public pass-through wrappers into direct re-exports (`export { target as name };`), and inlines and deletes internal wrappers whose references all stay in the same file. Cross-file internal wrappers are left for a person.

## When it stays silent

Each case has a variant in [`tests/fixtures/pass-through/variants/`](../../tests/fixtures/pass-through/variants/), an edit of the reported fixture that silences the finding:

- The wrapper changes an argument on the way. (`changed-argument`)
- A default value is a decision of the wrapper. (`default-value`)
- A deprecated alias is on its way out already. (`deprecated`)
- The wrapper does more than return the call. (`does-work`)
- A constructor factory passed around as a callback value cannot be replaced with `new Class`. (`factory-as-value`)
- A nested local closure (such as an event listener or React `useEffectEvent` wrapper) is not a hollow layer. (`local-closure`)
- A mutual forwarding cycle (`loadUser -> getUser -> loadUser`) has no outside target to call directly. (`mutual-cycle`)
- `getUser` takes a narrower type than `findUser`, so it says something `findUser` does not. (`narrows-type`)
- A file with `@ts-nocheck` is not checked. (`nocheck`)
- An internal wrapper calling a public factory stops at the public boundary instead of folding it into the chain. (`public-intermediate`)
- An explicit `*ForTesting` wrapper called only from tests is a deliberate test seam. (`test-seam`)
- A wrapper that fixes a generic function's type argument gives callers a type that a direct call would not. (`typed-specialization`)

Like every rule, it leaves out generated and vendored files and support code such as stories, fixtures and mocks.

## When the finding is wrong

Every finding ends with a `legit if:` line. If it applies, keep the code and say why next to it:

```ts
// tsuka-ignore[pass-through]: <why the code stays>
```

The comment covers the next line of code, or its own line when it follows code. `// tsuka-ignore-file[pass-through]: <why>` covers the whole file. tsuka ignores a comment without a reason and reports one that no longer silences anything.

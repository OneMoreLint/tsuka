# speculative-generic

**Profile:** experimental · **Severity:** warning · **Category:** Overwide interfaces

Type parameters that every use sets to the same type.

A type parameter that every use, three at least, sets to the same type. The rule looks at type parameters that are constrained, have a default or are given explicitly. An unconstrained type parameter inferred at each call is an ordinary utility and stays.

```text
warning[speculative-generic]: type parameter `T` of `firstOf` is `Item` in every use
  --> src/collections.ts:5:17
   |
 5 | export function firstOf<T extends Item>(items: T[]): T | undefined {
   |                 ^^^^^^^
   = evidence: 3 uses, tests included, give `T` the type `Item`: src/main.ts:16:3, src/main.ts:17:3, src/main.ts:18:3
   = evidence: `firstOf` is not passed around as a value and is not reachable from an entry point
   = fix: replace `T` with `Item` in `firstOf` and remove the type parameter
   = legit if: code outside the project uses `firstOf` with other types; then export it from an entry point
```

## When it stays silent

Each case has a variant in [`tests/fixtures/speculative-generic/variants/`](../../tests/fixtures/speculative-generic/variants/), an edit of the reported fixture that silences the finding:

- Uses with `any` say nothing about the type, even when they agree. (`any-argument`)
- Exported from an entry point, the generics have uses outside the project. (`entry-point`)
- Fewer than three uses do not show that the type parameter never varies. (`one-use`)
- The only uses are in another generic that passes its own type parameter on, so the type is open. (`own-type-parameter`)
- `firstOf` is passed around as a value, so not every use is a call that shows its type. (`passed-as-value`)
- Uses only in tests do not show that production code fixes the type parameter. (`test-only`)
- The uses give `T` two different types. (`two-types`)
- An unconstrained, non-defaulted type parameter inferred at every call site is a parametric utility. (`unconstrained-inferred`)

Like every rule, it leaves out generated and vendored files and support code such as stories, fixtures and mocks.

## When the finding is wrong

Every finding ends with a `legit if:` line. If it applies, keep the code and say why next to it:

```ts
// tsuka-ignore[speculative-generic]: <why the code stays>
```

The comment covers the next line of code, or its own line when it follows code. `// tsuka-ignore-file[speculative-generic]: <why>` covers the whole file. tsuka ignores a comment without a reason and reports one that no longer silences anything.

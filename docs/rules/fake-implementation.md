# fake-implementation

**Profile:** experimental · **Severity:** warning · **Category:** Hollow layers

Reachable production functions that return a constant or do nothing under a placeholder comment.

A production function or method reachable from production code (or a public entry point) whose entire body is empty or returns a trivial constant (`null`, `undefined`, boolean, number, string, empty array/object, `Promise.resolve(...)`) — without reading its parameters — next to a comment that calls it a placeholder (`TODO`, `FIXME`, `for now`, `in a real implementation`, `placeholder`, `stub`, `hardcoded`, etc.).

```text
warning[fake-implementation]: `chargeCard` ignores `cardId`, `amount` and always returns `{ ok: true }`
  --> src/billing.ts:2:17
   |
 2 | export function chargeCard(cardId: string, amount: number): { ok: boolean } {
   |                 ^^^^^^^^^^
   = evidence: its comment calls it a placeholder: "TODO: call Stripe in a real implementation"
   = evidence: production code reaches it
   = fix: implement `chargeCard` so it uses `cardId`, `amount`; until then, throw an error so the placeholder fails loudly
   = legit if: the constant or empty body is the intended behavior, such as a deliberate no-op; then reword the comment to say so instead of calling it a placeholder
```

## When it stays silent

Each case has a variant in [`tests/fixtures/fake-implementation/variants/`](../../tests/fixtures/fake-implementation/variants/), an edit of the reported fixture that silences the finding:

- Throwing an error makes an unimplemented stub fail loudly instead of silently faking success. (`fails-loudly`)
- A comment that explains the body is an intentional no-op or unsupported operation is not a placeholder. (`intentional-noop`)
- Without a placeholder comment, a constant return or empty body is left alone. (`no-placeholder-comment`)
- A class or function explicitly named as a stand-in (`Fake*`, `Mock*`, `Stub*`, `Noop*`, `InMemory*`, etc.) is expected to return canned values. (`standin-class`)
- A stub only called from tests is not reachable in production. (`test-only-stub`)
- An unreferenced private stub is dead code, not a live fake implementation. (`uncalled-stub`)
- Soft `"for now"` prose when every parameter is explicitly `_`-prefixed is treated as an intentional constant return. (`underscore-for-now`)
- A body that actually uses a parameter is not a pure constant stub. (`uses-parameter`)

Like every rule, it leaves out generated and vendored files and support code such as stories, fixtures and mocks.

## When the finding is wrong

Every finding ends with a `legit if:` line. If it applies, keep the code and say why next to it:

```ts
// tsuka-ignore[fake-implementation]: <why the code stays>
```

The comment covers the next line of code, or its own line when it follows code. `// tsuka-ignore-file[fake-implementation]: <why>` covers the whole file. tsuka ignores a comment without a reason and reports one that no longer silences anything.

# semantic-clone

**Profile:** slop · **Severity:** error · **Category:** Duplication

Functions and methods whose bodies match once locals are renamed.

Two functions or methods whose parameters and bodies are the same once local names are renamed, and whose other names resolve to the same declarations. Agents often write a helper again instead of finding the one that exists. The rule keeps the public or exported copy and reports the others.

```text
error[semantic-clone]: `showTotal` repeats the logic of `formatPrice` in src/billing/price.ts
  --> src/cart/total.ts:1:14
   |
 1 | export const showTotal = (value: number, unit: string): string => {
   |              ^^^^^^^^^
   = evidence: with locals renamed, the parameters and body match `formatPrice` at src/billing/price.ts:1:17; both use the same declarations
   = fix: call `formatPrice` from `src/billing/price.ts` instead, and remove `showTotal`
   = legit if: the copies are meant to change apart, for example in features owned by different teams
```

## When it stays silent

Each case has a variant in [`tests/fixtures/semantic-clone/variants/`](../../tests/fixtures/semantic-clone/variants/), an edit of the reported fixture that silences the finding:

- The same text calls two different functions, so the logic differs. (`different-callees`)
- A copy in a test is not checked. (`in-test`)
- Small functions match by chance. (`small`)
- Type guards with different target predicate types are not interchangeable clones. (`type-guard`)
- Two functions that differ only in a prefix unary operator (`+amount` vs `-value`) are not clones. (`unary-operator`)

Like every rule, it leaves out generated and vendored files and support code such as stories, fixtures and mocks.

## When the finding is wrong

Every finding ends with a `legit if:` line. If it applies, keep the code and say why next to it:

```ts
// tsuka-ignore[semantic-clone]: <why the code stays>
```

The comment covers the next line of code, or its own line when it follows code. `// tsuka-ignore-file[semantic-clone]: <why>` covers the whole file. tsuka ignores a comment without a reason and reports one that no longer silences anything.

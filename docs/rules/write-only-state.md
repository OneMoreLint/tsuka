# write-only-state

**Profile:** experimental · **Severity:** warning · **Category:** State & layers

Class fields and exported variables that code writes and nothing reads.

A class field or exported module variable that code assigns and nothing reads, tests included. Every write is dead work, and the field suggests state that something depends on when nothing does. An object that is spread, serialized or handed to code outside the project counts as read in full.

```text
warning[write-only-state]: `Counter.count` is written but never read
  --> src/counter.ts:2:3
   |
 2 |   count = 0;
   |   ^^^^^
   = evidence: written at src/counter.ts:11:10
   = evidence: no code, tests included, reads it by name or reads the whole object; `Counter` is not reachable from an entry point
   = fix: remove `Counter.count` and the assignments to it
   = legit if: code outside the project reads it, then export `Counter` from an entry point; or a serializer or framework reads it without naming it
```

## Fixing automatically

`tsuka fix` deletes write-only class fields (other than constructor parameter properties) and single-declarator exported `let`/`var` variables along with their write statements, when every initializer and assigned value is pure (no calls or side effects).

## When it stays silent

Each case has a variant in [`tests/fixtures/write-only-state/variants/`](../../tests/fixtures/write-only-state/variants/), an edit of the reported fixture that silences the finding:

- The field is read by destructuring. (`destructured`)
- Exported from an entry point, the state may be read outside the project. (`entry-point`)
- An array of the objects is handed to code outside the project, which may read any field of each one. (`handed-out-array`)
- The object is handed to code outside the project, which may read any field. (`handed-out`)
- The field implements an interface member, so the interface decides whether it is needed. (`implements`)
- Another module reads the variable through a namespace import. (`namespace-read`)
- The old value of `count++` is used, so the field is read. (`postfix-read`)
- A private field is left to the compiler, which reports it when nothing reads it. (`private`)
- A test reads the field. (`read-in-test`)
- The field is read through an interface the class fits. (`read-through-interface`)
- The object is spread, so every field is read. (`spread`)

Like every rule, it leaves out generated and vendored files and support code such as stories, fixtures and mocks.

## When the finding is wrong

Every finding ends with a `legit if:` line. If it applies, keep the code and say why next to it:

```ts
// tsuka-ignore[write-only-state]: <why the code stays>
```

The comment covers the next line of code, or its own line when it follows code. `// tsuka-ignore-file[write-only-state]: <why>` covers the whole file. tsuka ignores a comment without a reason and reports one that no longer silences anything.

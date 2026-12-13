# single-impl-abstraction

**Profile:** architecture · **Severity:** warning · **Category:** Hollow layers

Internal interfaces and abstract classes with one implementation and no test double.

An interface or abstract class with exactly one implementation in the project, no test double and no mock. Every reader has to go through the extra layer, and nothing varies behind it. A port in a dependency-inversion setup, where the implementation depends on the code that uses the interface, is left alone.

```text
warning[single-impl-abstraction]: abstract class `Handler` has one subclass, `UpperHandler`
  --> src/handlers.ts:1:23
   |
 1 | export abstract class Handler {
   |                       ^^^^^^^
   = evidence: `UpperHandler` at src/handlers.ts:9:14 is its only implementation; no other class, object literal, assertion or type argument makes one, tests included
   = evidence: `Handler` is not reachable from an entry point
   = fix: move the members of `Handler` into `UpperHandler` and remove `Handler`
   = legit if: a second implementation is planned, or code outside the project implements `Handler`; then export it from an entry point
```

## When it stays silent

Each case has a variant in [`tests/fixtures/single-impl-abstraction/variants/`](../../tests/fixtures/single-impl-abstraction/variants/), an edit of the reported fixture that silences the finding:

- A framework works with the decorated abstract class. (`decorated`)
- Exported from an entry point, the interface may have implementations outside the project. (`entry-point`)
- Another interface extends it. (`extended`)
- A class declared inside a function body cannot be named by callers outside the function. (`local-class`)
- Tests make one with a mocking library. (`mocked`)
- An object literal implements the interface too. (`object-literal`)
- A port: the implementation depends on the code that uses the interface, so that code cannot name it. (`port`)
- A test double implements the interface. (`test-double`)
- Two classes implement the interface. (`two-classes`)

Like every rule, it leaves out generated and vendored files and support code such as stories, fixtures and mocks.

## When the finding is wrong

Every finding ends with a `legit if:` line. If it applies, keep the code and say why next to it:

```ts
// tsuka-ignore[single-impl-abstraction]: <why the code stays>
```

The comment covers the next line of code, or its own line when it follows code. `// tsuka-ignore-file[single-impl-abstraction]: <why>` covers the whole file. tsuka ignores a comment without a reason and reports one that no longer silences anything.

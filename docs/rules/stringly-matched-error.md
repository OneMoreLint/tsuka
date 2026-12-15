# stringly-matched-error

**Profile:** experimental · **Severity:** warning · **Category:** Overwide interfaces

Catch branches that distinguish project errors by matching message text instead of error types or codes.

A production `catch` block or `.catch(...)` handler that branches on the caught error's message string (`err.message.includes(...)`, `.startsWith(...)`, `.endsWith(...)`, `===`, or `/regex/.test(err.message)`) when tsuka can trace a reachable `throw` inside the `try` block (or its call chain up to 6 hops, across files) whose literal or template error message matches that substring. Matching third-party or Node/database error messages stays silent because no matching project `throw` exists in the call graph.

```text
warning[stringly-matched-error]: distinguishes errors from `openSession` by matching message text `"rate limited"` with `includes`
  --> src/handler.ts:7:33
   |
 7 |     if (err instanceof Error && err.message.includes("rate limited")) {
   |                                 ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^
   = evidence: matches thrown message at src/session.ts:3:5
   = evidence: error messages are prose for humans: rewording the message silently breaks this branch
   = fix: throw a dedicated `Error` subclass (or attach a typed `code` field) from `openSession` and check it instead of matching the message text
   = legit if: the error text originates outside this project and exposes no error class or code to match on
```

## When it stays silent

Each case has a variant in [`tests/fixtures/stringly-matched-error/variants/`](../../tests/fixtures/stringly-matched-error/variants/), an edit of the reported fixture that silences the finding:

- Matching on a structured `err.code` property instead of `err.message` is resilient to message edits. (`error-code`)
- Matching on `err.name` is structured rather than prose matching. (`error-name`)
- Matching text that only originates from an external library (no matching project `throw` in the call chain) stays silent. (`external-error`)
- Checking `instanceof` on a dedicated error class does not depend on message wording. (`instanceof-check`)
- Passing `err.message` to a logger without branching on its text is not control flow. (`logging-only`)
- Matching in a test file (such as asserting an error message) is never flagged. (`test-file`)
- A project `throw` whose message does not match the checked substring does not link to the branch. (`unrelated-throw`)

Like every rule, it leaves out generated and vendored files and support code such as stories, fixtures and mocks.

## When the finding is wrong

Every finding ends with a `legit if:` line. If it applies, keep the code and say why next to it:

```ts
// tsuka-ignore[stringly-matched-error]: <why the code stays>
```

The comment covers the next line of code, or its own line when it follows code. `// tsuka-ignore-file[stringly-matched-error]: <why>` covers the whole file. tsuka ignores a comment without a reason and reports one that no longer silences anything.

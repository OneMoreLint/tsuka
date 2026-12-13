# undistinguished-error

**Profile:** slop · **Severity:** error · **Category:** Overwide interfaces

Internal `Error` subclasses that no code tells apart from other errors.

An `Error` subclass that no code tells apart from other errors: nothing checks it with `instanceof`, compares its `name`, names it in a type or reads a field of its own. Throwing it is the same as throwing the base error with a message, so the class adds only a name.

```text
error[undistinguished-error]: nothing tells `NotFoundError` apart from other errors
  --> src/errors.ts:1:14
   |
 1 | export class NotFoundError extends Error {}
   |              ^^^^^^^^^^^^^
   = evidence: constructed at src/main.ts:6:13
   = evidence: no code, tests included, checks it with `instanceof`, compares its `name`, names it in a type or reads a member of its own; `NotFoundError` is not reachable from an entry point
   = fix: throw the base error with a clear message and remove `NotFoundError`, or handle `NotFoundError` where it is caught
   = legit if: code outside the project tells `NotFoundError` apart, for example a client that checks `instanceof`; then export it from an entry point
```

## When it stays silent

Each case has a variant in [`tests/fixtures/undistinguished-error/variants/`](../../tests/fixtures/undistinguished-error/variants/), an edit of the reported fixture that silences the finding:

- A subclass of a project error whose own fields are read is distinguished through those base fields. (`base-fields`)
- The error carries a field of its own that callers read. (`code-field`)
- Exported from an entry point, the errors may be told apart outside the project. (`entry-point`)
- A signature names the error type, so callers work with it as a type. (`in-signature`)
- A caller tells the error apart with `instanceof`. (`instanceof`)
- A caller tells the error apart by the name it sets. (`name-compared`)
- The error is serialized, so its class shows in the output. (`serialized`)
- A test tells the error apart. (`tested`)

Like every rule, it leaves out generated and vendored files and support code such as stories, fixtures and mocks.

## When the finding is wrong

Every finding ends with a `legit if:` line. If it applies, keep the code and say why next to it:

```ts
// tsuka-ignore[undistinguished-error]: <why the code stays>
```

The comment covers the next line of code, or its own line when it follows code. `// tsuka-ignore-file[undistinguished-error]: <why>` covers the whole file. tsuka ignores a comment without a reason and reports one that no longer silences anything.

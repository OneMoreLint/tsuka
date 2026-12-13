# field-leak

**Profile:** architecture · **Severity:** warning · **Category:** State & layers

Class fields and exported objects that other modules change.

A class keeps its fields consistent through its methods. When code in another module assigns one of its fields, or changes a collection the field holds, those methods can no longer rely on the field. The same goes for an exported `const` object, array or collection that other modules change: the module that declares it no longer controls its state. Reading a field is never a leak.

```text
warning[field-leak]: `settings` is changed from other modules
  --> src/config.ts:1:14
   |
 1 | export const settings = { verbose: false, retries: 1 };
   |              ^^^^^^^^
   = evidence: changed at src/main.ts:14:10
   = evidence: `settings` is not reachable from an entry point
   = fix: make the changes through functions that `src/config.ts` exports, or pass the object to the code that changes it
   = legit if: it is a registry that other modules fill in once, at startup
```

## When it stays silent

Each case has a variant in [`tests/fixtures/field-leak/variants/`](../../tests/fixtures/field-leak/variants/), an edit of the reported fixture that silences the finding:

- A framework sets the fields of a decorated class. (`decorated-class`)
- A framework watches a decorated field, and code outside is meant to change it. (`decorated-field`)
- A function that fills in an object it has just created owns it. (`fresh-object`)
- An underscore-prefixed field written only by sibling modules in the same directory is package-internal friend state. (`friend-underscore`)
- Tests may reach into a class. (`from-test`)
- A getter that returns a copy keeps the field to itself. (`getter-copies`)
- A write to a mapped type derived from a class (`Partial<Queue>`) does not mutate a `Queue` instance. (`mapped-class`)
- A write to a value of a mapped type derived from an exported const object does not change that object. (`mapped-shared-object`)
- A field nobody reads is left to write-only-state. (`never-read`)
- A class without methods is a plain record. (`no-methods`)
- A field that no method of the class reads is not part of its invariant. (`not-read-by-owner`)
- A shared object changed only by its own module. (`own-module`)
- Companion code in the same module file shares the encapsulation boundary. (`same-file`)
- Storybook files are non-production support code. (`stories`)
- A subclass is an insider. (`subclass`)
- A write to a value typed with `typeof settings` does not change `settings` itself. (`typeof-shared-object`)
- Vitest test files (`*.vitest.ts`) are recognized as tests. (`vitest-file`)

Like every rule, it leaves out generated and vendored files and support code such as stories, fixtures and mocks.

## When the finding is wrong

Every finding ends with a `legit if:` line. If it applies, keep the code and say why next to it:

```ts
// tsuka-ignore[field-leak]: <why the code stays>
```

The comment covers the next line of code, or its own line when it follows code. `// tsuka-ignore-file[field-leak]: <why>` covers the whole file. tsuka ignores a comment without a reason and reports one that no longer silences anything.

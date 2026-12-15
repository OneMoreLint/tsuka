# unused-contract-member

**Profile:** experimental · **Severity:** warning · **Category:** Overwide interfaces

Interface members that no code uses through the interface.

A member of an interface that classes implement, which no code uses through the interface. When no member is used that way, the rule reports the interface itself. The classes may still use the member directly: it is the contract that is wider than its use.

```text
warning[unused-contract-member]: no member of `Plugin` is used through `Plugin`
  --> src/plugins.ts:1:18
   |
 1 | export interface Plugin {
   |                  ^^^^^^
   = evidence: `Analytics`, `Telemetry` implement `Plugin`, but no code, tests included, reaches a member through it or reads one by name from a value of another type
   = evidence: `Plugin` is not reachable from an entry point
   = fix: remove `Plugin` and its `implements` clauses; where it is named as a type, name the classes
   = legit if: code outside the project uses the classes through `Plugin`; then export it from an entry point
```

## Fixing automatically

`tsuka fix` removes unused members from interfaces (and from implementing classes when nothing uses them directly either). For an interface with no used members that is referenced only in `implements` clauses, it deletes the interface, its `implements` entries, its named imports, and any file left with no code.

## When it stays silent

Each case has a variant in [`tests/fixtures/unused-contract-member/variants/`](../../tests/fixtures/unused-contract-member/variants/), an edit of the reported fixture that silences the finding:

- The member repeats one that a base interface declares, and that one is used. (`base-declares`)
- Exported from an entry point, the interface may be used outside the project. (`entry-point`)
- The member names are read through `keyof`. (`keyof`)
- No class implements the interface: it describes data, and that is for other tools. (`no-class`)
- `clear` is called by name on a value of another type that the store is passed as. (`read-by-name`)
- The store is serialized, so every member is read. (`serialized`)
- Calling a member on an inferred union of implementing classes is a polymorphic use of that member. (`union-implementers`)
- `size` is called through the interface. (`used-through`)

Like every rule, it leaves out generated and vendored files and support code such as stories, fixtures and mocks.

## When the finding is wrong

Every finding ends with a `legit if:` line. If it applies, keep the code and say why next to it:

```ts
// tsuka-ignore[unused-contract-member]: <why the code stays>
```

The comment covers the next line of code, or its own line when it follows code. `// tsuka-ignore-file[unused-contract-member]: <why>` covers the whole file. tsuka ignores a comment without a reason and reports one that no longer silences anything.

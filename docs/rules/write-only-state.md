# write-only-state

**Profile:** experimental · **Severity:** warning · **Category:** State & layers · **Autofix:** yes

Catches class fields and exported module variables that code assigns and nothing ever reads, tests included.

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

`tsuka fix` deletes write-only class fields (other than constructor parameter properties) and single-declarator exported `let`/`var` variables along with their write statements when every initializer and assigned value is pure.

## When it stays silent

- Fields read directly, via destructuring, through an interface, via a namespace import, in a test, or via a postfix expression whose old value is used (`count++`).
- Objects spread, serialized, or handed out to external code (directly or inside an array), `private` fields (covered by `tsc`), and interface-implemented fields.
- Entry-point exports, generated, vendored, and support files. See [`tests/fixtures/write-only-state/variants/`](../../tests/fixtures/write-only-state/variants/).

## Suppressing

```ts
// tsuka-ignore[write-only-state]: inspected by telemetry serializer via Object.values
```

Applies to the next code line (or inline after code); use `// tsuka-ignore-file[write-only-state]: <reason>` for the whole file. Stale suppressions are noted and removed by `tsuka fix`.

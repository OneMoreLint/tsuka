# module-cycle

**Profile:** architecture · **Severity:** warning · **Category:** State & layers

Runtime import cycles between files or sibling directories.

Two files, or two sibling directories, that use each other's values at run time. The cycle makes load order matter and keeps the modules from being changed or tested apart. tsuka follows re-exports through barrel files and leaves out `import type`, dynamic `import()` and uses of types. The finding points at the weakest edge of the cycle: the one that needs the fewest declarations moved to break it.

```text
warning[module-cycle]: modules depend on each other in a cycle: src/a.ts → src/b.ts → src/a.ts
  --> src/a.ts:6:10
   |
 6 |   return format(id).trim();
   |          ^^^^^^
   = evidence: `src/a.ts` uses `format` from `src/b.ts`
   = evidence: `src/b.ts` uses `PREFIX` from `src/a.ts`
   = fix: break the cycle where `src/a.ts` uses `src/b.ts`: it needs only `format`; move it out of `src/b.ts`, into `src/a.ts` or into a new module that does not depend on `src/a.ts`
   = legit if: the files are one unit that is always loaded and changed together
```

## When it stays silent

Each case has a variant in [`tests/fixtures/module-cycle/variants/`](../../tests/fixtures/module-cycle/variants/), an edit of the reported fixture that silences the finding:

- A barrel file that re-exports both modules is seen through: `a` takes `format` from `b`, and `b` no longer uses `a`, so there is no cycle through `index`. (`barrel`)
- A dynamic `import()` does not create a static module-load cycle. (`dynamic-import`)
- `implements` names a type only. (`implements`)
- Accessing a property or method on an object typed with `import type` does not create a runtime import edge. (`instance-member`)
- The directories depend on each other in one direction only. (`one-way-directories`)
- The modules share only types, which do not order loading. (`types-only`)
- An import that nothing uses is not a dependency. (`unused-import`)

Like every rule, it leaves out generated and vendored files and support code such as stories, fixtures and mocks.

## When the finding is wrong

Every finding ends with a `legit if:` line. If it applies, keep the code and say why next to it:

```ts
// tsuka-ignore[module-cycle]: <why the code stays>
```

The comment covers the next line of code, or its own line when it follows code. `// tsuka-ignore-file[module-cycle]: <why>` covers the whole file. tsuka ignores a comment without a reason and reports one that no longer silences anything.

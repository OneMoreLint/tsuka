# pass-through-layer

**Profile:** experimental · **Severity:** warning · **Category:** Hollow layers

Classes where most public methods just forward unchanged to a single internal dependency.

A concrete, undecorated class with at least 3 public instance methods where at least 70% of those methods are single-statement forwarders to the same project dependency field, passing every parameter unchanged and returning the call directly (with optional `await`). Inherited and `override` methods are counted in the denominator but never as forwarders, so adapting an interface or base class stays silent.

```text
warning[pass-through-layer]: `UserService` is a pass-through layer over `UserRepo`
  --> src/service.ts:3:14
   |
 3 | export class UserService {
   |              ^^^^^^^^^^^
   = evidence: 3 of its 3 public methods only forward to `UserRepo`, passing their arguments unchanged
   = evidence: forwards `get` → `UserRepo.get`, `save` → `UserRepo.save`, `remove` → `UserRepo.remove`
   = fix: have callers use `UserRepo` directly and remove `UserService`, or give `UserService` real work such as validation, caching or error mapping
   = legit if: `UserService` is an intentional architectural boundary callers must go through instead of `UserRepo`
```

## When it stays silent

Each case has a variant in [`tests/fixtures/pass-through-layer/variants/`](../../tests/fixtures/pass-through-layer/variants/), an edit of the reported fixture that silences the finding:

- Fewer than 70% of public methods forward unchanged. (`below-threshold`)
- A decorated class (such as an injectable framework controller or service) may exist for framework wiring. (`decorated-class`)
- Forwarding methods that pass extra context or transformed arguments are doing real work. (`extra-context-arg`)
- Wrapping an external library class is an intentional anti-corruption layer. (`external-target`)
- Classes with fewer than 3 public instance methods are too small to be a forwarding layer. (`fewer-than-three`)
- Fixing a generic parameter of the wrapped dependency gives callers a narrower type. (`generic-specialization`)
- Implementing an interface or extending a base class adapts a contract rather than adding a hollow layer. (`interface-adapter`)
- A public API class hiding an internal dependency is an intentional facade. (`public-facade`)

Like every rule, it leaves out generated and vendored files and support code such as stories, fixtures and mocks.

## When the finding is wrong

Every finding ends with a `legit if:` line. If it applies, keep the code and say why next to it:

```ts
// tsuka-ignore[pass-through-layer]: <why the code stays>
```

The comment covers the next line of code, or its own line when it follows code. `// tsuka-ignore-file[pass-through-layer]: <why>` covers the whole file. tsuka ignores a comment without a reason and reports one that no longer silences anything.

# pass-through-layer

**Profile:** experimental · **Severity:** warning · **Category:** Hollow layers

Catches concrete, undecorated classes with at least 3 public instance methods where at least 70% just forward every parameter unchanged to the same internal dependency field.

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

- Classes with fewer than 3 public instance methods or fewer than 70% forwarding methods, abstract classes, and decorated classes.
- Methods that inject extra context or transform arguments, generic specializations (`UserRepo<string>`), and inherited or `override` interface/base-class adapters.
- Anti-corruption wrappers around external library classes and public API facades hiding an internal target.
- Generated, vendored, test, and support files. See [`tests/fixtures/pass-through-layer/variants/`](../../tests/fixtures/pass-through-layer/variants/).

## Suppressing

```ts
// tsuka-ignore[pass-through-layer]: public service boundary isolating callers from UserRepo
```

Applies to the next code line (or inline after code); use `// tsuka-ignore-file[pass-through-layer]: <reason>` for the whole file. Stale suppressions are noted and removed by `tsuka fix`.

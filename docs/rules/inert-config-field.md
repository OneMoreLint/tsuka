# inert-config-field

**Profile:** experimental · **Severity:** warning · **Category:** State & layers

Configuration fields loaded in production that no production code ever reads.

A field on an internal configuration type (interface, object type alias, class, or `z.object(...)` schema) that production code loads or parses — via `z.object(...).parse(...)` / `.safeParse(...)`, `JSON.parse(...) as Config`, `yaml.parse(...)`, `toml.parse(...)`, or `process.env` — when no production code ever reads that field (directly, via destructuring, via bracket access, or by reading the config object whole). Nested configuration types inside a loaded config type are checked as well.

```text
warning[inert-config-field]: config field `AppConfig.retryBudget` is loaded in production but never read
  --> src/config.ts:5:3
   |
 5 |   retryBudget: number;
   |   ^^^^^^^^^^^
   = evidence: `AppConfig` is loaded in production at src/load.ts:4:15
   = evidence: no production or test code reads `AppConfig.retryBudget`, and `AppConfig` is not read whole or exported from an entry point
   = fix: read `AppConfig.retryBudget` where the setting should take effect, or remove `retryBudget` from `AppConfig` and its config docs
   = legit if: `retryBudget` is accepted only for backwards compatibility with older config files, or read by another process after serialization
```

## When it stays silent

Each case has a variant in [`tests/fixtures/inert-config-field/variants/`](../../tests/fixtures/inert-config-field/variants/), an edit of the reported fixture that silences the finding:

- A type not named as configuration and parsed only from generic JSON (such as an API DTO) is not treated as app configuration. (`api-dto`)
- A `@deprecated` field is already scheduled for removal. (`deprecated-field`)
- Generic calls that are not config loaders (such as `React.useMemo<Config>()`) do not mark a type as loaded. (`non-loader-generic`)
- A configuration type that is never loaded in production is not flagged. (`not-loaded`)
- A configuration type exported from a package entry point is part of the public API. (`public-export`)
- Reading the field through string-literal bracket access (`cfg["field"]`) counts as a read. (`read-bracket`)
- Reading the field through destructuring (`const { field } = cfg`) counts as a read. (`read-destructured`)
- Reading the field directly (`cfg.field`) counts as a read. (`read-direct`)
- Passing the whole config object to serialization, spread, `Object.entries`/`Object.keys`, or an opaque boundary counts as reading its fields. (`whole-read`)
- A Zod schema chained with `.passthrough()` preserves arbitrary extra keys and is left alone. (`zod-passthrough`)
- A Zod schema with an explicit `ZodType<T>` annotation checks `T`'s fields rather than the schema literal. (`zod-typed-schema`)

Like every rule, it leaves out generated and vendored files and support code such as stories, fixtures and mocks.

## When the finding is wrong

Every finding ends with a `legit if:` line. If it applies, keep the code and say why next to it:

```ts
// tsuka-ignore[inert-config-field]: <why the code stays>
```

The comment covers the next line of code, or its own line when it follows code. `// tsuka-ignore-file[inert-config-field]: <why>` covers the whole file. tsuka ignores a comment without a reason and reports one that no longer silences anything.

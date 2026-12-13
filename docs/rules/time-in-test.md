# time-in-test

**Profile:** experimental · **Severity:** warning · **Category:** Tests

Unit tests that read the real clock or wait for real time without fake timers.

A unit test that calls `Date.now()` or `process.hrtime()`, or waits with `setTimeout` or `setInterval` and a delay, without fake timers. Such a test passes or fails with the machine's speed and the time of day. Fake timers in the file, in a setup file or in the Jest configuration silence the rule.

```text
warning[time-in-test]: test/clock.test.ts uses the real clock: `Date.now`, `setTimeout`
  --> test/clock.test.ts:6:18
   |
 6 |   const before = Date.now();
   |                  ^^^^^^^^^^
   = evidence: calls at test/clock.test.ts:6:18, test/clock.test.ts:7:34
   = evidence: neither this file, a setup file nor the test runner configuration turns on fake timers
   = fix: turn on fake timers (`vi.useFakeTimers()`, `jest.useFakeTimers()`) and set the time the test needs; instead of a fixed delay, wait for the event itself
   = legit if: the test measures real time on purpose, such as a benchmark or a timeout of real I/O
```

## When it stays silent

Each case has a variant in [`tests/fixtures/time-in-test/variants/`](../../tests/fixtures/time-in-test/variants/), an edit of the reported fixture that silences the finding:

- `Date.now()` used in `new Date(Date.now() + ...)` or a unique string ID is not clock flakiness. (`date-now-fixture`)
- End-to-end tests (`*.e2e.*`) test real processes and network I/O and cannot use fake timers. (`e2e`)
- The file turns on fake timers. (`fake-timers`)
- A `setTimeout` callback that aborts or rejects is a hang timeout guard, not a sleep. (`hang-guard`)
- A test helper file with no `it` or `test` cases is not flagged. (`helper-file`)
- The Jest configuration turns on fake timers for every test. (`jest-config`)
- `Date.now()` used to fill an object-literal timestamp fixture field is not clock flakiness. (`object-property-timestamp`)
- A project function with the name of a lib one is not the clock. (`own-function`)
- A setup file, with no test cases of its own, turns on fake timers for every test. (`setup-file`)
- Mocking `Date.now` with `spyOn(Date, "now")` controls `Date.now` without turning on fake timers. (`spy-on-date-now`)
- A zero delay only yields to the event loop; it does not wait for time. (`zero-delay`)

Like every rule, it leaves out generated and vendored files and support code such as stories, fixtures and mocks.

## When the finding is wrong

Every finding ends with a `legit if:` line. If it applies, keep the code and say why next to it:

```ts
// tsuka-ignore[time-in-test]: <why the code stays>
```

The comment covers the next line of code, or its own line when it follows code. `// tsuka-ignore-file[time-in-test]: <why>` covers the whole file. tsuka ignores a comment without a reason and reports one that no longer silences anything.

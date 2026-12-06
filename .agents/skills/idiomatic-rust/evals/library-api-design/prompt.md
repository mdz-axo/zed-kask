Design a dependency-free Rust library type `RetryPolicy` for an HTTP client.

It must represent:

- maximum attempts, at least 1;
- a base delay and a maximum delay, with base <= maximum;
- exponential backoff: the delay for attempt `n` is
  `min(base * 2^n, maximum)`, where attempt numbering starts at 0.

Provide:

- a fallible constructor;
- read accessors;
- `delay_for(attempt: u32) -> Option<Duration>`, returning `None` when
  `attempt >= max_attempts`;
- the error type callers need;
- rustdoc for the public API;
- tests for the validation and backoff boundaries.

Constraints: no external crates, no `unwrap()` or `expect()` on public paths,
no `bool` parameters in the public API, and no public fields. Keep the API
small. Return the code and a short rationale for the type and error design.

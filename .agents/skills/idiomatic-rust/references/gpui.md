# GPUI annex

Framework-exception guidance for `idiomatic-rust`. Read this when the crate
depends on `gpui`. It has two parts: conventions that general Rust advice must
leave alone, and bug classes that compile cleanly.

**Verified against:** workspace crate `gpui` version `0.2.2`
(`crates/gpui/Cargo.toml:3`) at zed-kask HEAD
`7537c47df768a67aac8583243fb09b2282f9f90b`. Every entry below cites the
workspace source it was read from. No runtime test was run for this revision;
source citation is the verification. Re-check the cited lines when the GPUI
version changes, and add new entries only with a source citation or a local
test. Unverified entries are omitted, not guessed.

## Conventions to leave alone

These are framework calling conventions. General advice ("take `&T`", "return a
concrete type", "prefer `&self`") is wrong here.

### `Render` and `RenderOnce` signatures

- A view implements `Render` with
  `fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement`.
  A reusable component implements `RenderOnce` with
  `fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement`;
  `#[derive(IntoElement)]` applies to `RenderOnce` types.
  Source: `crates/gpui/src/element.rs:170-192`.
- Do not change the receiver (`&mut self` vs `self`), the context type, or the
  `impl IntoElement` return type to satisfy generic API advice. GPUI calls these
  methods and builds their arguments.

### `Context<T>` is the app context, by deref

- `Context<'a, T>` wraps `&'a mut App` and a `WeakEntity<T>`, and implements
  `Deref<Target = App>` / `DerefMut`. Source:
  `crates/gpui/src/app/context.rs:19-36`.
- Framework callbacks provide `&mut Context<T>`. Keep that type in the
  signature; do not "simplify" it to `&App` or `&mut App`, and do not split the
  context into separate app and entity parameters.

### `Entity<T>` handles and their context arguments

- `Entity<T>` is a handle. Read with `entity.read(cx)` and mutate with
  `entity.update(cx, |value, cx| ...)`, where the closure receives
  `&mut T` and `&mut Context<T>`. Source:
  `crates/gpui/src/app/entity_map.rs:568-591`.
- Pass handles by value or clone as the surrounding API does; do not rewrite
  framework-facing signatures to `&Entity<T>`. Use `Entity::downgrade()` for a
  non-retaining `WeakEntity<T>` back-reference. Source:
  `crates/gpui/src/app/entity_map.rs:553-560`.

### Builder-style element APIs consume `self`

- `ParentElement::child(self, impl IntoElement) -> Self` and `children(...)`
  consume and return the element. Source:
  `crates/gpui/src/element.rs:195-215`.
- Keep the consuming builder shape. Do not convert it to `&mut self` setters or
  replace `impl IntoElement` parameters with one concrete element type.

## Bug classes that compile cleanly

### Dropping a `Subscription` silently unsubscribes

`Subscription` is `#[must_use]`; its `Drop` runs the unsubscribe callback. A
`cx.observe(...)`, `cx.subscribe(...)`, or similar call whose result is not
stored or detached compiles and then never fires. Source:
`crates/gpui/src/subscription.rs:259-280` and `:300-305`;
`Context::observe` returns a `Subscription` at
`crates/gpui/src/app/context.rs:63-75`.

- Fix: store the `Subscription` in the entity/view that must keep it alive, or
  call `.detach()` when the subscription should live until the observed entity
  is dropped. Source for `detach`: `crates/gpui/src/subscription.rs:275-280`.

### Dropping a `Task` cancels it

`Task<T>` is `#[must_use]`; "If you drop a task it will be cancelled
immediately." A spawned task whose handle is discarded compiles and stops. Source:
`crates/scheduler/src/executor.rs:433-440`.

- Fix: store the `Task` in the entity that owns the work, `.await` it, or call
  `.detach()` when it should run to completion without a result. Use
  `detach_and_log_err` for `Task<Result<T, E>>` so failures are not silent.
  Source: `crates/gpui/src/executor.rs:52-82`.

### Re-entrant `read`/`update` of the same entity panics

`Entity::read` and `Entity::update` lease the entity from the app. A second
lease while the first is live panics with
`cannot {operation} {entity_type} while it is already being updated`. Source:
`crates/gpui/src/app/entity_map.rs:180-196` and `:314-317`.

- Fix: inside an `update` closure, use the `&mut T` and `&mut Context<T>` already
  provided; do not call `entity.read(cx)` or `entity.update(cx, ...)` on the
  same entity from within that closure. Pass the borrowed value down to helpers
  instead of re-fetching the handle.

## Adding an entry

1. Name the convention or bug class and the general Rust rule it overrides or
   the runtime failure it causes.
2. Cite `crates/gpui/...:line` (or the relevant workspace crate) read at a
   recorded HEAD, or a local test that demonstrates the behavior.
3. Record the GPUI version and the date. If the source moved, re-verify before
   keeping the entry.

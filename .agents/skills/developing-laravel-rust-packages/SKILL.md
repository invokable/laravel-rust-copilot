---
name: developing-laravel-rust-packages
description: Develops Laravel for Rust packages (social-login drivers, notification channels, AI providers, and other framework extensions) using the installed framework's bundled Markdown documentation. Use when adding or changing a driver, channel, or provider, registering a package with the framework, or using any framework API (HTTP client, configuration, queues, testing fakes) from package code.
---

# Developing Laravel for Rust Packages

This repository is a package, not an application. It extends Laravel for Rust with drivers, channels, or providers that applications register. There are no handlers, models, or migrations here—do not import application patterns into package code.

## 1. Consult the Installed Framework Docs First

The `laravel-rust` crate bundles the complete Markdown documentation for the exact version this package depends on. Always check the relevant guide before using or changing a framework API—never guess from Laravel PHP or other Rust frameworks, and never start by reading the framework's source code.

Locate the docs directory for this project:

```sh
node .agents/skills/developing-laravel-rust-packages/scripts/docs-path.mjs
```

Start with `<docs>/documentation.md` for the full table of contents, or open the guide you need directly. The guides package work uses most:

| Topic | Guide |
| --- | --- |
| Writing and registering packages | `packages.md` |
| Social login drivers | `social-login.md` |
| Notification channels, queued notifications | `notifications.md`, `queues.md` |
| AI providers, tools, streaming, classification | `ai.md` |
| HTTP client | `http-client.md` |
| Configuration, container services | `configuration.md`, `services.md` |
| Validation & errors | `validation.md`, `errors.md` |
| Localization | `localization.md` |
| Testing, fakes | `testing.md` |

Every other guide is reachable from `documentation.md`. If a topic is not in the table above, look it up there before concluding it is undocumented.

### Where to look, in order

1. **This repository's `AGENTS.md`** — repository-specific rules and which guide is primary here.
2. **The bundled docs** (above) — they match the pinned dependency version exactly, so they are the source of truth for framework APIs.
3. **The Japanese documentation at kawax.biz** (`https://kawax.biz/jp/rust/`, same slugs as the bundled guides, e.g. `https://kawax.biz/jp/rust/http-client`) — the complete documentation in Japanese. Useful for reading in Japanese or getting the overall picture. It may reflect a newer release than the pinned dependency; if it disagrees with the bundled docs, the bundled docs win, and note the discrepancy in the pull request description.
4. **The framework repository's `docs/` on the `0.x` branch** — only to check what an unreleased version will change. Do not implement against unreleased APIs unless the issue explicitly says to.
5. **This repository's existing code** — the sibling driver/channel/provider next to the one you are adding. Follow its shape rather than introducing a second way to do the same job.
6. **The external service's official documentation** — for provider/channel specifications and limits (endpoints, scopes, character limits). Limits come from the official values, never from memory or a summary.
7. **Dependency source code is a last resort.** Read it only to confirm a type signature or internal behavior the docs do not cover. For example, how to use the HTTP client is in `docs/http-client.md`—read that before opening the client implementation. If you do read dependency source, record in the pull request description which file you checked, what you confirmed, and why the docs were not enough. Do not copy internal implementation patterns into package code.

## 2. Package Conventions

- One driver/channel/provider per file, named after it (`src/{name}.rs`), registered in `src/lib.rs` behind its Cargo feature. Follow the sibling files for registration, naming, and test shape.
- Each driver/channel/provider gets its own Cargo feature, included in `default`. Tie any extra dependency to that feature as optional (e.g. `discord = ["dep:serde_json"]`) so applications that disable default features do not pull it in.
- Keep `laravel-rust = { default-features = false }` as it is. A package must not force framework capabilities (database, redis, AI, …) on applications that do not use them; enable only the framework features this package actually needs, and check `Cargo.toml` before using an optional one.
- Messages and payloads that pass through queues must be `Serialize`/`Deserialize`. Anything stored in a queued message is persisted—including header values—so treat message fields as stored data, not secrets.
- Split payload/profile conversion into testable functions, and cover them with unit tests. Where the framework provides a fake for the surface you extend (see `testing.md`), test through the fake as well.
- Name types with domain nouns and operations with verbs; avoid catch-all `helpers`/`common`/`utils` modules. Comments are for non-obvious *why* only (an external API quirk, a subtle invariant), one concise line.

## 3. Security & Limits

- Authentication is not authorization, and validation is not authorization. A driver that proves who a user is does not decide what they may do.
- Never log secrets: tokens, client secrets, authorization headers, or URLs that embed them. Redact URLs before logging, following the existing channels.
- Read environment variables through the framework's configuration (`configuration.md`), not scattered `std::env` reads. Credentials follow the `{PROVIDER}_CLIENT_ID` / `{PROVIDER}_CLIENT_SECRET` or `{CHANNEL}_...` naming in `AGENTS.md`, and missing configuration surfaces as a send-time/registration error, matching the existing code.
- Check external service limits (character counts, payload sizes, rate limits) against the official documentation and validate before sending, in the same place the existing drivers/channels validate. A limit copied from a summary or another SDK is a bug waiting to ship.
- Read the current time via `laravel::now()` where the framework is in scope, so tests can control time.

## 4. Before Opening a Pull Request

- Run the same commands CI runs (see `AGENTS.md`), including feature-combination checks such as `--no-default-features` and the new feature alone.
- In the pull request description, record specification decisions (endpoints, scopes, field mapping, environment variable names) with the official documentation URLs they came from, any bundled-vs-published docs discrepancy, and any dependency source you had to read and why.
- Update the README table (name, credentials/settings, limits, notes) for anything user-visible you added.

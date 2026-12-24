# laravel-rust-copilot

GitHub Copilot as an AI text provider for
[Laravel for Rust](https://laravel.com/rust), built on the
[official Copilot SDK](https://github.com/microsoft/copilot-sdk) for Rust
(`copilot-sdk` 2.0.16) against Laravel Rust 0.5.0.
Select it with `AI_PROVIDER=copilot` and use the usual Laravel AI API:
text generation, streaming, and tool calls (executed by the Laravel
agent loop, not inside the Copilot session).

This package provides text generation only. Classification is not
supported: Laravel for Rust does not expose the classification
provider trait for external implementations (it is `pub(crate)`), so
there is no registration point for it, and this package does not
offer a separate classification API of its own. The
[Go version](https://github.com/invokable/laravel-go-copilot)
supports classification as well.

Usage consumes your Copilot subscription's AI credits, the same pool
as the Copilot CLI. There is no API key; authentication is a GitHub
token or the Copilot CLI login.

## Installation

```shell
cargo add laravel-rust-copilot
```

The Copilot runtime is bundled through the official SDK's
`bundled-in-process` feature, so no separate bundling step is needed
(unlike the Go version). Two platform notes:

- On Linux, building requires the OpenSSL 3 development files
  (for example `libssl-dev` on Debian/Ubuntu).
- With a musl static CRT, the in-process runtime cannot be loaded;
  use the `stdio` connection instead (the default).

Registration is two steps. First add the service provider, then add
the provider to the `Ai` configuration in `src/app.rs`.
`provider_config()` returns a `CustomProvider` with the model tiers
already set:

```rust
use laravel::Application;
use laravel::config::ai::Ai;
use laravel_rust_copilot::CopilotServiceProvider;

Application::configure()
    .with_providers(|providers| {
        providers.add(CopilotServiceProvider::default());
    })
    .with_config(|config, env| {
        let mut ai = Ai::from_env(env);

        ai.add_provider("copilot", laravel_rust_copilot::provider_config());

        config.set(ai);
    })
```

Then set `AI_PROVIDER=copilot` in `.env`.

An application can override this provider by registering its own
driver under the same name in `with_services`, which runs after
package providers.

## Configuration

| Environment variable | Meaning | Default |
| --- | --- | --- |
| `COPILOT_GITHUB_TOKEN` | Explicit GitHub token | ambient auth (`GH_TOKEN`, `GITHUB_TOKEN`, CLI login, `gh auth`) |
| `COPILOT_MODEL` | Balanced / default tier model | `auto` |
| `COPILOT_MODEL_CHEAPEST` | Cheapest tier model | `gpt-6-luna` |
| `COPILOT_MODEL_SMARTEST` | Smartest tier model | `gpt-6.2-astra` |
| `COPILOT_CONNECTION` | `stdio`, `inprocess`, or `tcp` | `stdio` |
| `COPILOT_BASE_DIRECTORY` | Runtime session state directory | `laravel-rust-copilot` under the OS temp directory |
| `COPILOT_TCP_HOST` / `COPILOT_TCP_PORT` | Runtime address for `tcp` | `127.0.0.1` / — |
| `COPILOT_CLI_PATH` | Runtime executable (read by the SDK) | bundled runtime |

Options can also be set in code with the `CopilotOptions` builder,
passed to `CopilotServiceProvider::with_options(...)`. Code options
take precedence over the environment.

The default `stdio` connection spawns the runtime as a child process,
so a runtime crash cannot take the application down. `inprocess`
loads the runtime library into the application process (the official
SDK default) with no crash isolation. `tcp` connects to a runtime you
run yourself.

## How it works

Each Laravel model step runs in a disposable Copilot session
(`ClientMode::Empty`, only your tools exposed). The conversation
history — including tool results — is passed on every step, so the
Laravel loop stays the source of truth. Tool calls end the turn and
are returned for the Laravel loop to execute and approve; nothing
runs inside the session.

Notes and current limitations:

- Every step carries the runtime's system prompt (roughly 3k input
  tokens) plus the full history, so token usage is higher than a
  direct API provider.
- `ToolChoice::Required` / named tool choice is expressed as an
  instruction; the runtime has no hard forcing, so a step can still
  come back without a tool call.
- Attachments and provider-hosted tools (web search, etc.) are
  rejected with an explicit error.
- Temperature, top-p, seed, and stop sequences are not supported by
  the runtime and are ignored. Reasoning effort and structured
  output schemas are passed through.
- Classification is not supported, as described above: the
  classification provider trait is not public in Laravel for Rust
  (`pub(crate)`), so an external package cannot register one. Use
  another provider for `AI_CLASSIFICATION_PROVIDER`.

## Development

```shell
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

Tests use a fake runner and never touch a real runtime, so they
consume no AI credits. Integration tests against a real runtime are
marked `#[ignore]`, run manually, and consume AI credits:

```shell
cargo test -- --ignored
```

## License

MIT

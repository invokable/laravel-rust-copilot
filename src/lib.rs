//! GitHub Copilot as an AI text provider for Laravel for Rust, built on
//! the official Copilot SDK for Rust.
//!
//! Text generation only: Laravel for Rust does not expose a classification
//! trait for external packages yet, so classification is not provided (the
//! Go package, `invokable/laravel-go-copilot`, covers both and is the
//! reference for design decisions, error conversion, and environment
//! variable names).
//!
//! Register the service provider, add the provider to the `Ai` config, and
//! select it with `AI_PROVIDER=copilot`:
//!
//! ```ignore
//! use laravel::Application;
//! use laravel::config::ai::Ai;
//! use laravel_rust_copilot::CopilotServiceProvider;
//!
//! Application::configure()
//!     .with_providers(|providers| {
//!         providers.add(CopilotServiceProvider::default());
//!     })
//!     .with_config(|config, env| {
//!         let mut ai = Ai::from_env(env);
//!         ai.add_provider("copilot", laravel_rust_copilot::provider_config());
//!         config.set(ai);
//!     })
//!     // ...
//! ```
//!
//! Usage consumes your Copilot subscription's AI credits, the same pool
//! as the Copilot CLI. There is no API key; authentication is a GitHub
//! token or the Copilot CLI login. Tool calls are captured and returned
//! for the Laravel agent loop to execute; nothing runs inside the Copilot
//! session.
//!
//! An application can always override this provider by registering its
//! own driver under the name `copilot` in `with_services`, which runs
//! after every package provider.

mod config;
mod convert;
mod errors;
mod provider;
mod session;

pub use config::{Connection, CopilotOptions, provider_config, provider_config_with};
pub use provider::CopilotProvider;

use laravel::config::{Config, Env};
use laravel::container::Registrar;
use laravel::foundation::ServiceProvider;

/// Registers the `copilot` AI text provider driver.
#[derive(Default)]
pub struct CopilotServiceProvider {
    options: CopilotOptions,
}

impl CopilotServiceProvider {
    /// Register with code options (they take precedence over the
    /// environment).
    pub fn with_options(options: CopilotOptions) -> Self {
        Self { options }
    }
}

impl ServiceProvider for CopilotServiceProvider {
    fn config(&self, config: &mut Config, env: &Env) {
        config.set(self.options.clone().fill_from_env(env));
        config.discover(env!("CARGO_CRATE_NAME"), env);
    }

    fn register(&self, app: &mut Registrar) {
        app.ai().extend("copilot", async |app, definition| {
            // Per-provider settings win over the service provider options.
            let options = match definition.settings::<CopilotOptions>() {
                Some(settings) => settings.clone().fill_from_process_env(),
                None => app
                    .config()
                    .get::<CopilotOptions>()
                    .cloned()
                    .unwrap_or_default()
                    .fill_from_process_env(),
            };
            Ok(CopilotProvider::new(options))
        });
    }
}

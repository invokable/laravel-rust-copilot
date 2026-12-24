//! Provider configuration: code options, environment variables, and defaults.
//!
//! The environment variable names and defaults match the Go package
//! (`invokable/laravel-go-copilot`), which is the reference implementation.

use std::path::PathBuf;

use laravel::config::Env;
use laravel::config::ai::{CustomProvider, ProviderConfig};

/// How the provider connects to the Copilot runtime.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Connection {
    /// Spawn the runtime as a child process (default). A runtime crash
    /// cannot take the application down.
    #[default]
    Stdio,
    /// Load the runtime library into the application process (the official
    /// SDK default). No crash isolation.
    InProcess,
    /// Connect to a runtime you run yourself over TCP.
    Tcp,
}

impl Connection {
    fn parse(value: &str) -> Result<Self, String> {
        match value {
            "" | "stdio" => Ok(Self::Stdio),
            "inprocess" => Ok(Self::InProcess),
            "tcp" => Ok(Self::Tcp),
            other => Err(format!(
                "unknown COPILOT_CONNECTION {other:?} (want stdio, inprocess, or tcp)"
            )),
        }
    }
}

/// Options for the Copilot provider. Code options take precedence over
/// environment variables, which take precedence over the defaults.
///
/// The token is never printed: `Debug` shows only whether one is set.
#[derive(Clone, Default)]
pub struct CopilotOptions {
    token: Option<String>,
    connection: Option<Connection>,
    connection_raw: Option<String>,
    base_directory: Option<PathBuf>,
    cli_path: Option<PathBuf>,
    model: Option<String>,
    cheapest_model: Option<String>,
    smartest_model: Option<String>,
    tcp_host: Option<String>,
    tcp_port: Option<u16>,
}

impl std::fmt::Debug for CopilotOptions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CopilotOptions")
            .field("token_set", &self.token.is_some())
            .field("connection", &self.connection)
            .field("base_directory", &self.base_directory)
            .field("cli_path", &self.cli_path)
            .field("model", &self.model)
            .field("cheapest_model", &self.cheapest_model)
            .field("smartest_model", &self.smartest_model)
            .field("tcp_host", &self.tcp_host)
            .field("tcp_port", &self.tcp_port)
            .finish()
    }
}

impl CopilotOptions {
    /// Start from the defaults (environment variables still apply).
    pub fn new() -> Self {
        Self::default()
    }

    /// Explicit GitHub token. Without one, ambient auth applies
    /// (`GH_TOKEN`, `GITHUB_TOKEN`, Copilot CLI login, `gh auth`).
    pub fn with_token(mut self, token: impl Into<String>) -> Self {
        self.token = Some(token.into());
        self
    }

    /// Runtime connection mode. Default: [`Connection::Stdio`].
    pub fn with_connection(mut self, connection: Connection) -> Self {
        self.connection = Some(connection);
        self.connection_raw = None;
        self
    }

    /// Directory where the runtime keeps session state.
    /// Default: `laravel-rust-copilot` under the OS temp directory.
    pub fn with_base_directory(mut self, dir: impl Into<PathBuf>) -> Self {
        self.base_directory = Some(dir.into());
        self
    }

    /// Runtime executable. Default: the bundled runtime, or
    /// `COPILOT_CLI_PATH` when set (read by the SDK).
    pub fn with_cli_path(mut self, path: impl Into<PathBuf>) -> Self {
        self.cli_path = Some(path.into());
        self
    }

    /// Model tiers. Empty strings keep the environment/default value.
    pub fn with_models(
        mut self,
        model: impl Into<String>,
        cheapest: impl Into<String>,
        smartest: impl Into<String>,
    ) -> Self {
        let model = model.into();
        let cheapest = cheapest.into();
        let smartest = smartest.into();
        if !model.is_empty() {
            self.model = Some(model);
        }
        if !cheapest.is_empty() {
            self.cheapest_model = Some(cheapest);
        }
        if !smartest.is_empty() {
            self.smartest_model = Some(smartest);
        }
        self
    }

    /// Fill unset fields from the environment.
    pub(crate) fn fill_from_env(mut self, env: &Env) -> Self {
        if self.token.is_none() {
            self.token = env.get::<String>("COPILOT_GITHUB_TOKEN");
        }
        if self.connection.is_none() && self.connection_raw.is_none() {
            self.connection_raw = env.get::<String>("COPILOT_CONNECTION");
        }
        if self.base_directory.is_none() {
            self.base_directory = env
                .get::<String>("COPILOT_BASE_DIRECTORY")
                .map(PathBuf::from);
        }
        if self.model.is_none() {
            self.model = env.get::<String>("COPILOT_MODEL");
        }
        if self.cheapest_model.is_none() {
            self.cheapest_model = env.get::<String>("COPILOT_MODEL_CHEAPEST");
        }
        if self.smartest_model.is_none() {
            self.smartest_model = env.get::<String>("COPILOT_MODEL_SMARTEST");
        }
        if self.tcp_host.is_none() {
            self.tcp_host = env.get::<String>("COPILOT_TCP_HOST");
        }
        if self.tcp_port.is_none() {
            self.tcp_port = env.get::<u16>("COPILOT_TCP_PORT");
        }
        self
    }

    /// Fill unset fields from the process environment. `Application::run`
    /// loads `.env` into the process environment, so this sees `.env` too.
    pub(crate) fn fill_from_process_env(self) -> Self {
        self.fill_from_env(&Env::from_process())
    }

    pub(crate) fn token(&self) -> Option<&str> {
        self.token.as_deref().filter(|token| !token.is_empty())
    }

    pub(crate) fn connection(&self) -> Result<Connection, String> {
        if let Some(connection) = self.connection {
            return Ok(connection);
        }
        Connection::parse(self.connection_raw.as_deref().unwrap_or(""))
    }

    pub(crate) fn base_directory(&self) -> PathBuf {
        self.base_directory
            .clone()
            .unwrap_or_else(|| std::env::temp_dir().join("laravel-rust-copilot"))
    }

    pub(crate) fn cli_path(&self) -> Option<&PathBuf> {
        self.cli_path.as_ref()
    }

    pub(crate) fn tcp_host(&self) -> String {
        self.tcp_host
            .clone()
            .unwrap_or_else(|| "127.0.0.1".to_owned())
    }

    pub(crate) fn tcp_port(&self) -> u16 {
        self.tcp_port.unwrap_or(0)
    }

    /// Balanced / default tier model.
    pub fn model(&self) -> String {
        self.model.clone().unwrap_or_else(|| "auto".to_owned())
    }

    /// Cheapest tier model.
    pub fn cheapest_model(&self) -> String {
        self.cheapest_model
            .clone()
            .unwrap_or_else(|| "gpt-6-luna".to_owned())
    }

    /// Smartest tier model.
    pub fn smartest_model(&self) -> String {
        self.smartest_model
            .clone()
            .unwrap_or_else(|| "gpt-6.2-astra".to_owned())
    }

    /// Resolve a tier name (`cheapest` / `balanced` / `smartest` / empty)
    /// to a model ID; anything else passes through unchanged.
    pub(crate) fn resolve_model(&self, model: &str) -> String {
        match model {
            "cheapest" => self.cheapest_model(),
            "smartest" => self.smartest_model(),
            "balanced" | "" => self.model(),
            other => other.to_owned(),
        }
    }
}

/// The `Ai` provider configuration for the `copilot` provider, with the
/// model tiers resolved from the environment:
///
/// ```ignore
/// ai.add_provider("copilot", laravel_rust_copilot::provider_config());
/// ```
pub fn provider_config() -> CustomProvider {
    provider_config_with(CopilotOptions::new().fill_from_process_env())
}

/// [`provider_config`] with explicit options (code options win over the
/// environment).
pub fn provider_config_with(options: CopilotOptions) -> CustomProvider {
    let options = options.fill_from_process_env();
    ProviderConfig::custom("copilot")
        .default_model(options.model())
        .cheapest_model(options.cheapest_model())
        .smartest_model(options.smartest_model())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_go_package() {
        let options = CopilotOptions::new();
        assert_eq!(options.model(), "auto");
        assert_eq!(options.cheapest_model(), "gpt-6-luna");
        assert_eq!(options.smartest_model(), "gpt-6.2-astra");
        assert_eq!(options.connection(), Ok(Connection::Stdio));
        assert_eq!(options.tcp_host(), "127.0.0.1");
        assert_eq!(options.resolve_model("cheapest"), "gpt-6-luna");
        assert_eq!(options.resolve_model("balanced"), "auto");
        assert_eq!(options.resolve_model(""), "auto");
        assert_eq!(options.resolve_model("gpt-6-luna"), "gpt-6-luna");
    }

    #[test]
    fn environment_fills_unset_fields_only() {
        let env = Env::from_iter([
            ("COPILOT_MODEL", "env-model"),
            ("COPILOT_CONNECTION", "inprocess"),
            ("COPILOT_TCP_PORT", "4321"),
        ]);
        let options = CopilotOptions::new()
            .with_models("code-model", "", "")
            .fill_from_env(&env);
        assert_eq!(options.model(), "code-model");
        assert_eq!(options.connection(), Ok(Connection::InProcess));
        assert_eq!(options.tcp_port(), 4321);
    }

    #[test]
    fn unknown_connection_is_an_error() {
        let env = Env::from_iter([("COPILOT_CONNECTION", "carrier-pigeon")]);
        let options = CopilotOptions::new().fill_from_env(&env);
        assert!(options.connection().is_err());
    }
}

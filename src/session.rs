//! The disposable-session runner on top of the official Copilot SDK.
//!
//! One Laravel model step is one session: history is passed in full, tool
//! calls are captured (terminal tools that do nothing) and returned for the
//! Laravel loop to execute, and the session is disconnected.

use std::sync::Arc;

use async_trait::async_trait;
use copilot_sdk::{
    CliProgram, Client, ClientGitHubOptions, ClientMode, ClientOptions, CreateSessionOptions,
    InProcessRuntimeOptions, MessageOptions, RuntimeConnection, SessionEvent,
    SpawnedProcessOptions, SystemMessageConfig, Tool, ToolResult,
};
use laravel::Error;
use laravel::ai::{Cancelled, ToolCall, Usage};
use serde_json::Value;
use tokio::sync::{Mutex, mpsc};

use crate::config::{Connection, CopilotOptions};
use crate::convert::{RunRequest, ToolSpec};
use crate::errors::{SessionError, convert_error, convert_session_error, provider_error};

#[derive(Debug, Clone)]
pub(crate) enum RunEvent {
    TextDelta(String),
    ReasoningDelta(String),
}

#[derive(Debug, Clone, Default)]
pub(crate) struct RunResult {
    pub text: String,
    pub reasoning: String,
    pub tool_calls: Vec<ToolCall>,
    pub usage: Usage,
    pub finish_raw: Option<String>,
    pub model: Option<String>,
    pub response_id: Option<String>,
}

#[async_trait]
pub(crate) trait Runner: Send + Sync {
    async fn run(
        &self,
        request: RunRequest,
        events: mpsc::Sender<RunEvent>,
    ) -> Result<RunResult, Error>;
}

pub(crate) struct SdkRunner {
    options: CopilotOptions,
    client: Mutex<Option<Arc<Client>>>,
}

impl SdkRunner {
    pub fn new(options: CopilotOptions) -> Self {
        Self {
            options,
            client: Mutex::new(None),
        }
    }

    async fn ensure_client(&self) -> Result<Arc<Client>, Error> {
        let mut slot = self.client.lock().await;
        if let Some(client) = &*slot {
            return Ok(client.clone());
        }
        let connection = self.options.connection().map_err(provider_error)?;
        let runtime = match connection {
            Connection::Stdio => {
                let mut process = SpawnedProcessOptions::new()
                    .with_owned(|owned| owned.with_base_directory(self.options.base_directory()));
                if let Some(path) = self.options.cli_path() {
                    process = process.with_program(CliProgram::Path(path.clone()));
                }
                RuntimeConnection::for_spawned_stdio(process)
            }
            Connection::InProcess => RuntimeConnection::for_in_process(
                InProcessRuntimeOptions::new()
                    .with_owned(|owned| owned.with_base_directory(self.options.base_directory())),
            ),
            Connection::Tcp => {
                RuntimeConnection::for_tcp(self.options.tcp_host(), self.options.tcp_port())
            }
        };
        let mut options = ClientOptions::new(ClientMode::Empty).with_runtime(runtime);
        if let Some(token) = self.options.token() {
            let token = token.to_owned();
            options = options.with_github(|github: ClientGitHubOptions| {
                github.with_token(token).with_use_logged_in_user(false)
            });
        }
        // On failure nothing is cached, so the next request retries.
        let client = Client::start(options)
            .await
            .map_err(|error| convert_error(&error))?;
        let client = Arc::new(client);
        *slot = Some(client.clone());
        Ok(client)
    }

    async fn run_inner(
        &self,
        request: RunRequest,
        events: mpsc::Sender<RunEvent>,
    ) -> Result<RunResult, Error> {
        let client = self.ensure_client().await?;

        let available: Vec<String> = request
            .tools
            .iter()
            .map(|tool| format!("custom:{}", tool.name))
            .collect();
        let definitions: Vec<Tool> = request.tools.iter().map(sdk_tool).collect();
        let mut options = CreateSessionOptions::default()
            .with_model(request.model.clone())
            .with_tools(|tools| {
                tools
                    .with_definitions(definitions)
                    .with_available_tools(available)
            })
            .with_permissions(|permissions| permissions.approve_all_permissions())
            .with_events(|events| events.with_streaming(true));
        if !request.instructions.is_empty() {
            options = options.with_system_message(
                SystemMessageConfig::new()
                    .with_mode("append")
                    .with_content(request.instructions.clone()),
            );
        }
        if let Some(effort) = &request.reasoning_effort {
            let effort = effort.clone();
            options = options.with_inference(|inference| inference.with_reasoning_effort(effort));
        }

        let session = client
            .create_session(options)
            .await
            .map_err(|error| convert_error(&error))?;

        let result = async {
            let mut subscription = session.subscribe();
            let mut message = MessageOptions::new(request.prompt.clone());
            if let Some(schema) = &request.response_schema {
                message = message.with_response_schema(schema.clone());
            }
            let send = session.send_and_wait(message);
            tokio::pin!(send);

            let mut result = RunResult::default();
            let mut session_error: Option<SessionError> = None;
            let response = loop {
                tokio::select! {
                    response = &mut send => break response,
                    event = subscription.recv() => {
                        if let Ok(event) = event {
                            collect_event(&event, &mut result, &mut session_error, &events).await;
                        }
                    }
                }
            };
            // Drain events that arrived with the final response.
            while let Ok(Ok(event)) =
                tokio::time::timeout(std::time::Duration::from_millis(5), subscription.recv()).await
            {
                collect_event(&event, &mut result, &mut session_error, &events).await;
            }

            if let Some(error) = session_error {
                return Err(convert_session_error(&error));
            }
            let response = response.map_err(|error| convert_error(&error))?;
            if let Some(event) = response {
                apply_final_message(&event, &mut result);
            }
            Ok(result)
        }
        .await;

        let _ = session.disconnect().await;
        result
    }
}

#[async_trait]
impl Runner for SdkRunner {
    async fn run(
        &self,
        request: RunRequest,
        events: mpsc::Sender<RunEvent>,
    ) -> Result<RunResult, Error> {
        match request.timeout {
            Some(timeout) => {
                match tokio::time::timeout(timeout, self.run_inner(request, events)).await {
                    Ok(result) => result,
                    Err(_) => Err(Error::from(Cancelled)),
                }
            }
            None => self.run_inner(request, events).await,
        }
    }
}

/// A capture-only tool: terminal, so the turn ends at the call and the
/// request list on the final message is what we return. Nothing executes
/// inside the session.
fn sdk_tool(spec: &ToolSpec) -> Tool {
    Tool::new(spec.name.clone())
        .with_description(spec.description.clone())
        .with_parameters(spec.parameters.clone())
        .with_is_terminal(true)
        .with_skip_permission(true)
        .with_handler(Arc::new(CaptureHandler))
}

struct CaptureHandler;

#[async_trait]
impl copilot_sdk::tool::ToolHandler for CaptureHandler {
    async fn call(
        &self,
        _invocation: copilot_sdk::ToolInvocation,
    ) -> Result<ToolResult, copilot_sdk::Error> {
        Ok(ToolResult::Text("captured".to_owned()))
    }
}

async fn collect_event(
    event: &SessionEvent,
    result: &mut RunResult,
    session_error: &mut Option<SessionError>,
    events: &mpsc::Sender<RunEvent>,
) {
    match event.event_type.as_str() {
        "assistant.message_delta" => {
            if let Some(delta) = string_field(&event.data, "deltaContent")
                && !delta.is_empty()
            {
                let _ = events.send(RunEvent::TextDelta(delta)).await;
            }
        }
        "assistant.reasoning_delta" => {
            if let Some(delta) = string_field(&event.data, "deltaContent")
                && !delta.is_empty()
            {
                let _ = events.send(RunEvent::ReasoningDelta(delta)).await;
            }
        }
        "assistant.usage" => {
            add_usage(&event.data, &mut result.usage);
            if let Some(finish) = string_field(&event.data, "finishReason")
                && !finish.is_empty()
            {
                result.finish_raw = Some(finish);
            }
        }
        "session.error" => {
            *session_error = Some(SessionError {
                error_type: string_field(&event.data, "errorType").unwrap_or_default(),
                message: string_field(&event.data, "message").unwrap_or_default(),
                error_code: string_field(&event.data, "errorCode"),
                retry_after_seconds: event.data.get("retryAfterSeconds").and_then(Value::as_f64),
            });
        }
        _ => {}
    }
}

fn apply_final_message(event: &SessionEvent, result: &mut RunResult) {
    if event.event_type != "assistant.message" {
        return;
    }
    if let Some(content) = string_field(&event.data, "content") {
        result.text = content;
    }
    if let Some(reasoning) = string_field(&event.data, "reasoningText") {
        result.reasoning = reasoning;
    }
    result.model = string_field(&event.data, "model");
    result.response_id = string_field(&event.data, "messageId");
    if let Some(requests) = event.data.get("toolRequests").and_then(Value::as_array) {
        result.tool_calls = requests
            .iter()
            .map(|request| ToolCall {
                id: string_field(request, "toolCallId").unwrap_or_default(),
                name: string_field(request, "name").unwrap_or_default(),
                arguments: request
                    .get("arguments")
                    .filter(|value| !value.is_null())
                    .cloned()
                    .unwrap_or_else(|| serde_json::json!({})),
                result_id: None,
            })
            .collect();
    }
}

fn add_usage(data: &Value, usage: &mut Usage) {
    usage.input_tokens += tokens(data, "inputTokens");
    usage.output_tokens += tokens(data, "outputTokens");
    add_optional(&mut usage.cache_read_input_tokens, data, "cacheReadTokens");
    add_optional(
        &mut usage.cache_write_input_tokens,
        data,
        "cacheWriteTokens",
    );
    add_optional(&mut usage.reasoning_tokens, data, "reasoningTokens");
}

fn tokens(data: &Value, field: &str) -> u64 {
    data.get(field)
        .and_then(Value::as_i64)
        .map(|value| value.max(0) as u64)
        .unwrap_or(0)
}

fn add_optional(slot: &mut Option<u64>, data: &Value, field: &str) {
    if data.get(field).is_some_and(|value| !value.is_null()) {
        *slot = Some(slot.unwrap_or(0) + tokens(data, field));
    }
}

fn string_field(data: &Value, field: &str) -> Option<String> {
    data.get(field).and_then(Value::as_str).map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn event(event_type: &str, data: Value) -> SessionEvent {
        serde_json::from_value(json!({
            "id": "event-1",
            "timestamp": "2026-12-24T00:00:00Z",
            "type": event_type,
            "data": data,
        }))
        .unwrap()
    }

    #[tokio::test]
    async fn collects_deltas_usage_and_session_error() {
        let (tx, mut rx) = mpsc::channel(16);
        let mut result = RunResult::default();
        let mut session_error = None;
        collect_event(
            &event("assistant.message_delta", json!({"deltaContent": "hel"})),
            &mut result,
            &mut session_error,
            &tx,
        )
        .await;
        collect_event(
            &event(
                "assistant.usage",
                json!({"inputTokens": 10, "outputTokens": 3, "cacheReadTokens": 4, "finishReason": "stop"}),
            ),
            &mut result,
            &mut session_error,
            &tx,
        )
        .await;
        collect_event(
            &event(
                "session.error",
                json!({"errorType": "rate_limit", "message": "slow down", "retryAfterSeconds": 2.5}),
            ),
            &mut result,
            &mut session_error,
            &tx,
        )
        .await;
        assert!(matches!(rx.recv().await, Some(RunEvent::TextDelta(delta)) if delta == "hel"));
        assert_eq!(result.usage.input_tokens, 10);
        assert_eq!(result.usage.cache_read_input_tokens, Some(4));
        assert_eq!(result.finish_raw.as_deref(), Some("stop"));
        let error = session_error.unwrap();
        assert_eq!(error.error_type, "rate_limit");
        assert_eq!(error.retry_after_seconds, Some(2.5));
    }

    #[test]
    fn final_message_tool_requests_are_captured() {
        let mut result = RunResult::default();
        apply_final_message(
            &event(
                "assistant.message",
                json!({
                    "content": "",
                    "messageId": "msg-1",
                    "model": "gpt-6-luna",
                    "toolRequests": [
                        {"name": "get_weather", "toolCallId": "call_1", "arguments": {"city": "Fukuoka"}},
                        {"name": "get_time", "toolCallId": "call_2"}
                    ]
                }),
            ),
            &mut result,
        );
        assert_eq!(result.tool_calls.len(), 2);
        assert_eq!(result.tool_calls[0].arguments, json!({"city": "Fukuoka"}));
        assert_eq!(result.tool_calls[1].arguments, json!({}));
        assert_eq!(result.response_id.as_deref(), Some("msg-1"));
    }
}

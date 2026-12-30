//! The `TextProvider` implementation.

use std::sync::Arc;

use laravel::Result;
use laravel::ai::{FinishReason, StepEvent, StepRequest, StepResponse, StepStream, TextProvider};
use tokio::sync::mpsc;

use crate::config::CopilotOptions;
use crate::convert::prepare;
use crate::errors::PROVIDER;
use crate::session::{RunEvent, RunResult, Runner, SdkRunner};

/// GitHub Copilot as a Laravel AI text provider.
///
/// Register it through [`crate::CopilotServiceProvider`], or pass an
/// instance directly with `ai::custom_provider`.
pub struct CopilotProvider {
    options: CopilotOptions,
    runner: Arc<dyn Runner>,
}

impl CopilotProvider {
    /// A provider with the given options (environment variables fill the
    /// rest).
    pub fn new(options: CopilotOptions) -> Self {
        let options = options.fill_from_process_env();
        Self {
            runner: Arc::new(SdkRunner::new(options.clone())),
            options,
        }
    }

    #[cfg(test)]
    fn with_runner(options: CopilotOptions, runner: Arc<dyn Runner>) -> Self {
        Self { options, runner }
    }
}

impl Default for CopilotProvider {
    fn default() -> Self {
        Self::new(CopilotOptions::new())
    }
}

impl TextProvider for CopilotProvider {
    async fn stream_step(&self, request: &StepRequest) -> Result<StepStream> {
        let run = prepare(&self.options, request)?;
        let requested_model = run.model.clone();
        let runner = self.runner.clone();

        let (event_tx, mut event_rx) = mpsc::channel::<RunEvent>(16);
        let (step_tx, step_rx) = mpsc::channel::<Result<StepEvent>>(16);

        tokio::spawn(async move {
            let run_task = tokio::spawn(async move { runner.run(run, event_tx).await });
            while let Some(event) = event_rx.recv().await {
                let step = match event {
                    RunEvent::TextDelta(delta) => StepEvent::TextDelta {
                        id: "copilot-text".to_owned(),
                        delta,
                    },
                    RunEvent::ReasoningDelta(delta) => StepEvent::ReasoningDelta {
                        id: "copilot-reasoning".to_owned(),
                        delta,
                    },
                };
                if step_tx.send(Ok(step)).await.is_err() {
                    run_task.abort();
                    return;
                }
            }
            match run_task.await {
                Ok(Ok(result)) => {
                    for call in &result.tool_calls {
                        if step_tx
                            .send(Ok(StepEvent::ToolCall(call.clone())))
                            .await
                            .is_err()
                        {
                            return;
                        }
                    }
                    if step_tx
                        .send(Ok(StepEvent::Usage(result.usage.clone())))
                        .await
                        .is_err()
                    {
                        return;
                    }
                    let _ = step_tx
                        .send(Ok(StepEvent::Finish(finish_response(
                            result,
                            &requested_model,
                        ))))
                        .await;
                }
                Ok(Err(error)) => {
                    let _ = step_tx.send(Err(error)).await;
                }
                Err(_) => {}
            }
        });

        Ok(Box::pin(futures_util::stream::unfold(
            step_rx,
            |mut rx| async move { rx.recv().await.map(|item| (item, rx)) },
        )))
    }
}

fn finish_response(result: RunResult, requested_model: &str) -> StepResponse {
    let finish_reason = if !result.tool_calls.is_empty() {
        FinishReason::ToolCalls
    } else {
        match result.finish_raw.as_deref() {
            Some("length") | Some("max_tokens") => FinishReason::Length,
            Some("content_filter") => FinishReason::ContentFilter,
            Some("stop") | Some("") | None => FinishReason::Stop,
            Some(_) => FinishReason::Unknown,
        }
    };
    StepResponse {
        text: result.text,
        reasoning: result.reasoning,
        tool_calls: result.tool_calls,
        finish_reason,
        raw_finish_reason: result.finish_raw,
        usage: result.usage,
        raw_usage: serde_json::Value::Null,
        provider: PROVIDER.to_owned(),
        model: result
            .model
            .filter(|model| !model.is_empty())
            .unwrap_or_else(|| requested_model.to_owned()),
        response_id: result.response_id,
        continuation_token: None,
        replay_blocks: Vec::new(),
        citations: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use futures_util::StreamExt;
    use laravel::Error;
    use laravel::ai::{Message, ReasoningEffort, ResponseFormat, ToolCall, Usage};
    use serde_json::json;

    struct FakeRunner;

    #[async_trait]
    impl Runner for FakeRunner {
        async fn run(
            &self,
            _request: crate::convert::RunRequest,
            events: mpsc::Sender<RunEvent>,
        ) -> Result<RunResult, Error> {
            let _ = events.send(RunEvent::TextDelta("hel".to_owned())).await;
            let _ = events.send(RunEvent::TextDelta("lo".to_owned())).await;
            Ok(RunResult {
                text: "hello".to_owned(),
                tool_calls: vec![ToolCall {
                    id: "call_1".to_owned(),
                    name: "get_weather".to_owned(),
                    arguments: json!({"city": "Fukuoka"}),
                    result_id: None,
                }],
                usage: Usage {
                    input_tokens: 10,
                    output_tokens: 3,
                    cache_read_input_tokens: None,
                    cache_write_input_tokens: None,
                    reasoning_tokens: None,
                },
                finish_raw: Some("stop".to_owned()),
                model: Some("gpt-6-luna".to_owned()),
                response_id: Some("msg-1".to_owned()),
                ..Default::default()
            })
        }
    }

    fn request() -> StepRequest {
        StepRequest {
            provider: "copilot".to_owned(),
            model: "cheapest".to_owned(),
            instructions: None,
            messages: vec![Message::user("hi")],
            tools: Vec::new(),
            tool_choice: None,
            response_format: ResponseFormat::Text,
            max_tokens: None,
            temperature: None,
            top_p: None,
            stop_sequences: Vec::new(),
            reasoning: ReasoningEffort::ProviderDefault,
            cache_instructions: false,
            cache_tool_definitions: false,
            continuation_token: None,
            timeout: None,
            provider_options: Default::default(),
        }
    }

    #[tokio::test]
    async fn stream_step_emits_deltas_tool_call_usage_and_finish() {
        let provider = CopilotProvider::with_runner(CopilotOptions::new(), Arc::new(FakeRunner));
        let mut stream = provider.stream_step(&request()).await.unwrap();
        let mut kinds = Vec::new();
        let mut finish = None;
        while let Some(event) = stream.next().await {
            match event.unwrap() {
                StepEvent::TextDelta { delta, .. } => kinds.push(format!("text:{delta}")),
                StepEvent::ToolCall(call) => kinds.push(format!("tool:{}", call.name)),
                StepEvent::Usage(usage) => kinds.push(format!("usage:{}", usage.input_tokens)),
                StepEvent::Finish(response) => finish = Some(response),
                other => kinds.push(format!("other:{other:?}")),
            }
        }
        assert_eq!(
            kinds,
            ["text:hel", "text:lo", "tool:get_weather", "usage:10"]
        );
        let finish = finish.unwrap();
        assert_eq!(finish.text, "hello");
        // Tool calls win over the raw "stop" finish reason.
        assert_eq!(finish.finish_reason, FinishReason::ToolCalls);
        assert_eq!(finish.provider, "copilot");
        assert_eq!(finish.model, "gpt-6-luna");
    }

    #[tokio::test]
    async fn generate_step_collects_the_stream() {
        let provider = CopilotProvider::with_runner(CopilotOptions::new(), Arc::new(FakeRunner));
        let response = provider.generate_step(&request()).await.unwrap();
        assert_eq!(response.text, "hello");
        assert_eq!(response.tool_calls.len(), 1);
    }

    /// Real Copilot connection; consumes AI credits. Run manually:
    /// `cargo test -- --ignored`
    #[tokio::test]
    #[ignore = "consumes AI credits"]
    async fn integration_text_and_tool_capture() {
        use laravel::ai::{ToolChoice, ToolDefinition};

        let provider = CopilotProvider::default();
        let mut req = request();
        req.messages = vec![Message::user("Reply with exactly: ok")];
        let response = provider.generate_step(&req).await.unwrap();
        assert!(response.text.to_lowercase().contains("ok"));

        req.messages = vec![Message::user(
            "What is the weather in Fukuoka? Use the get_weather tool.",
        )];
        req.tools = vec![ToolDefinition::Function {
            name: "get_weather".to_owned(),
            description: "Get the current weather for a city".to_owned(),
            parameters: json!({
                "type": "object",
                "properties": {"city": {"type": "string"}},
                "required": ["city"]
            }),
            strict: false,
        }];
        req.tool_choice = Some(ToolChoice::Required);
        let response = provider.generate_step(&req).await.unwrap();
        assert_eq!(response.tool_calls.len(), 1);
        assert_eq!(response.tool_calls[0].name, "get_weather");
    }
}

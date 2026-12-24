//! Converting a Laravel step request into one disposable-session run.
//! The history format matches the Go package.

use std::time::Duration;

use laravel::Error;
use laravel::ai::{
    ContentPart, Message, ProviderTool, ReasoningEffort, ResponseFormat, Role, StepRequest,
    ToolChoice, ToolDefinition, ToolOutput, UnsupportedAttachment,
};
use serde_json::Value;

use crate::config::CopilotOptions;
use crate::errors::{PROVIDER, provider_error};

#[derive(Debug, Clone)]
pub(crate) struct ToolSpec {
    pub name: String,
    pub description: String,
    pub parameters: Value,
}

#[derive(Debug, Clone)]
pub(crate) struct RunRequest {
    pub model: String,
    pub prompt: String,
    pub instructions: String,
    pub tools: Vec<ToolSpec>,
    pub reasoning_effort: Option<String>,
    pub response_schema: Option<Value>,
    pub timeout: Option<Duration>,
}

pub(crate) fn prepare(
    options: &CopilotOptions,
    request: &StepRequest,
) -> Result<RunRequest, Error> {
    let prompt = history_prompt(&request.messages)?;
    let tools = convert_tools(request)?;
    Ok(RunRequest {
        model: options.resolve_model(&request.model),
        prompt,
        instructions: instructions(request),
        tools,
        reasoning_effort: reasoning_effort(request.reasoning),
        response_schema: response_schema(&request.response_format),
        timeout: request.timeout,
    })
}

fn history_prompt(messages: &[Message]) -> Result<String, Error> {
    if messages.is_empty() {
        return Err(provider_error("no messages in request"));
    }
    for message in messages {
        if message.attachments().next().is_some() {
            return Err(Error::from(UnsupportedAttachment {
                provider: PROVIDER.to_owned(),
                message: "attachments are not supported by the Copilot provider yet".to_owned(),
            }));
        }
    }
    if messages.len() == 1 && messages[0].role == Role::User {
        return Ok(messages[0].text());
    }

    let mut prompt = String::from(
        "Continue the following conversation. Tool results shown are already available; \
         do not repeat a tool call whose result is shown. Respond to the last user message, \
         calling tools only if still needed.\n",
    );
    for message in messages {
        match message.role {
            Role::System => push_turn(&mut prompt, "System", &message.text()),
            Role::User => push_turn(&mut prompt, "User", &message.text()),
            Role::Assistant => {
                let text = message.text();
                if !text.is_empty() {
                    push_turn(&mut prompt, "Assistant", &text);
                }
                for call in message.tool_calls() {
                    let arguments = if call.arguments.is_null() {
                        "{}".to_owned()
                    } else {
                        call.arguments.to_string()
                    };
                    push_turn(
                        &mut prompt,
                        "Assistant",
                        &format!("(called tool {} with {arguments})", call.name),
                    );
                }
            }
            Role::Tool => {
                for result in message.tool_results_iter() {
                    let label = if result.failed || result.denied {
                        format!("Tool error ({})", result.name)
                    } else {
                        format!("Tool result ({})", result.name)
                    };
                    push_turn(&mut prompt, &label, &tool_output_text(&result.output));
                }
            }
        }
    }
    Ok(prompt)
}

fn push_turn(prompt: &mut String, label: &str, body: &str) {
    prompt.push('\n');
    prompt.push_str(label);
    prompt.push_str(": ");
    prompt.push_str(body);
    prompt.push('\n');
}

fn tool_output_text(output: &ToolOutput) -> String {
    match output {
        ToolOutput::Text(text) => text.clone(),
        ToolOutput::Json(value) => {
            if value.is_null() {
                "{}".to_owned()
            } else {
                value.to_string()
            }
        }
        ToolOutput::Content(parts) => parts
            .iter()
            .filter_map(|part| match part {
                ContentPart::Text { text } => Some(text.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n"),
    }
}

fn convert_tools(request: &StepRequest) -> Result<Vec<ToolSpec>, Error> {
    if matches!(request.tool_choice, Some(ToolChoice::None)) {
        return Ok(Vec::new());
    }
    let mut tools = Vec::new();
    for definition in &request.tools {
        match definition {
            ToolDefinition::Function {
                name,
                description,
                parameters,
                ..
            } => tools.push(ToolSpec {
                name: name.clone(),
                description: description.clone(),
                parameters: parameters.clone(),
            }),
            ToolDefinition::Provider(tool) => {
                let kind = match tool {
                    ProviderTool::WebSearch { .. } => "web_search",
                    ProviderTool::WebFetch { .. } => "web_fetch",
                    ProviderTool::CodeExecution => "code_execution",
                    ProviderTool::FileSearch { .. } => "file_search",
                };
                return Err(provider_error(format!(
                    "tool {:?} of kind {kind:?} is not supported by the Copilot provider",
                    definition.name()
                )));
            }
        }
    }
    Ok(tools)
}

fn instructions(request: &StepRequest) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Some(instructions) = &request.instructions
        && !instructions.trim().is_empty()
    {
        parts.push(instructions.clone());
    }
    // The runtime has no hard tool-choice forcing; guide by instruction,
    // as the Go package does.
    match &request.tool_choice {
        Some(ToolChoice::Required) => parts.push(
            "You must call at least one of the available tools in this step. \
             Do not answer with plain text instead of a tool call."
                .to_owned(),
        ),
        Some(ToolChoice::Tool(name)) => parts.push(format!(
            "You must call the {name:?} tool in this step. \
             Do not answer with plain text instead of that tool call."
        )),
        _ => {}
    }
    parts.join("\n\n")
}

fn reasoning_effort(effort: ReasoningEffort) -> Option<String> {
    match effort {
        ReasoningEffort::ProviderDefault | ReasoningEffort::None => None,
        ReasoningEffort::Minimal | ReasoningEffort::Low => Some("low".to_owned()),
        ReasoningEffort::Medium => Some("medium".to_owned()),
        ReasoningEffort::High => Some("high".to_owned()),
        ReasoningEffort::Max => Some("max".to_owned()),
    }
}

fn response_schema(format: &ResponseFormat) -> Option<Value> {
    match format {
        ResponseFormat::JsonSchema { schema, .. }
            if schema.as_object().is_some_and(|object| !object.is_empty()) =>
        {
            Some(schema.clone())
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use laravel::ai::{Message, ToolCall, ToolResult};
    use serde_json::json;

    fn request(messages: Vec<Message>) -> StepRequest {
        StepRequest {
            provider: "copilot".to_owned(),
            model: "cheapest".to_owned(),
            instructions: None,
            messages,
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

    #[test]
    fn single_user_message_is_the_prompt() {
        let run = prepare(
            &CopilotOptions::new(),
            &request(vec![Message::user("hello")]),
        )
        .unwrap();
        assert_eq!(run.prompt, "hello");
        assert_eq!(run.model, "gpt-6-luna");
    }

    #[test]
    fn history_is_framed_with_tool_turns() {
        let mut assistant = Message::assistant("");
        assistant.content.push(ContentPart::ToolCall(ToolCall {
            id: "call_1".to_owned(),
            name: "get_weather".to_owned(),
            arguments: json!({"city": "Fukuoka"}),
            result_id: None,
        }));
        let mut tool = Message::tool_results(vec![ToolResult {
            id: "call_1".to_owned(),
            name: "get_weather".to_owned(),
            arguments: json!({"city": "Fukuoka"}),
            output: ToolOutput::Json(json!({"temp": 15})),
            result_id: None,
            failed: false,
            denied: false,
        }]);
        tool.role = Role::Tool;
        let run = prepare(
            &CopilotOptions::new(),
            &request(vec![Message::user("weather?"), assistant, tool]),
        )
        .unwrap();
        assert!(run.prompt.contains("\nUser: weather?\n"));
        assert!(
            run.prompt
                .contains("Assistant: (called tool get_weather with {\"city\":\"Fukuoka\"})")
        );
        assert!(
            run.prompt
                .contains("Tool result (get_weather): {\"temp\":15}")
        );
    }

    #[test]
    fn provider_tools_are_rejected_but_ignored_when_choice_is_none() {
        let mut req = request(vec![Message::user("hi")]);
        req.tools = vec![ToolDefinition::Provider(ProviderTool::WebSearch {
            max_uses: None,
            allowed_domains: Vec::new(),
            blocked_domains: Vec::new(),
        })];
        assert!(prepare(&CopilotOptions::new(), &req).is_err());
        req.tool_choice = Some(ToolChoice::None);
        assert!(
            prepare(&CopilotOptions::new(), &req)
                .unwrap()
                .tools
                .is_empty()
        );
    }

    #[test]
    fn required_tool_choice_adds_guidance() {
        let mut req = request(vec![Message::user("hi")]);
        req.tool_choice = Some(ToolChoice::Required);
        let run = prepare(&CopilotOptions::new(), &req).unwrap();
        assert!(run.instructions.contains("must call at least one"));
    }
}

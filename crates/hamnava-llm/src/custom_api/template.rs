//! Structural JSON substitution and native request serialization.

use std::collections::BTreeMap;

use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde_json::{json, Value};

use super::config::{invalid, CustomApiConfig, CustomApiFormat};
use crate::{ChatRequest, ProviderError};

const MAX_TEMPLATE_BYTES: usize = 65536;
const REQUEST_VARIABLES: &[&str] = &[
    "model",
    "system_prompt",
    "user_text",
    "max_tokens",
    "messages",
    "tools",
    "image_base64",
    "image_data_url",
];
const TOOL_VARIABLES: &[&str] = &["tool_name", "tool_description", "tool_parameters"];

fn parse_template(source: &str, allowed: &[&str]) -> Result<Value, ProviderError> {
    if source.len() > MAX_TEMPLATE_BYTES {
        return Err(invalid("template is too large"));
    }
    let template: Value =
        serde_json::from_str(source).map_err(|_| invalid("template must be valid JSON"))?;
    check(&template, allowed, 0)?;
    Ok(template)
}

fn check(value: &Value, allowed: &[&str], depth: u32) -> Result<(), ProviderError> {
    if depth > 32 {
        return Err(invalid("template nesting is too deep"));
    }
    match value {
        Value::String(text) if text.contains("{{") || text.contains("}}") => {
            let name = text.strip_prefix("{{").and_then(|v| v.strip_suffix("}}"));
            if !name.is_some_and(|v| allowed.contains(&v)) {
                return Err(invalid("unknown or partial template placeholder"));
            }
        }
        Value::Array(values) => {
            for value in values {
                check(value, allowed, depth + 1)?;
            }
        }
        Value::Object(values) => {
            for (key, value) in values {
                if key.contains("{{") || key.contains("}}") {
                    return Err(invalid("template keys cannot be expanded"));
                }
                check(value, allowed, depth + 1)?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn contains(value: &Value, needle: &str) -> bool {
    match value {
        Value::String(text) => text == needle,
        Value::Array(values) => values.iter().any(|v| contains(v, needle)),
        Value::Object(values) => values.values().any(|v| contains(v, needle)),
        _ => false,
    }
}

pub(super) fn validate_template(config: &CustomApiConfig) -> Result<(), ProviderError> {
    let body = parse_template(&config.request_template, REQUEST_VARIABLES)?;
    if !body.is_object() {
        return Err(invalid("request template must be a JSON object"));
    }
    if !contains(&body, "{{messages}}")
        && (!contains(&body, "{{system_prompt}}") || !contains(&body, "{{user_text}}"))
    {
        return Err(invalid(
            "template must preserve both system prompt and user context",
        ));
    }
    if config.tools && !contains(&body, "{{tools}}") {
        return Err(invalid("tool support requires the tools placeholder"));
    }
    if config.vision
        && !contains(&body, "{{messages}}")
        && !contains(&body, "{{image_base64}}")
        && !contains(&body, "{{image_data_url}}")
    {
        return Err(invalid("vision support requires an image placeholder"));
    }
    if config.tools {
        let tool = parse_template(&config.tool_template, TOOL_VARIABLES)?;
        if !tool.is_object()
            || !contains(&tool, "{{tool_name}}")
            || !contains(&tool, "{{tool_parameters}}")
        {
            return Err(invalid(
                "tool template must preserve names and argument schemas",
            ));
        }
    }
    Ok(())
}

fn expand(value: &Value, variables: &BTreeMap<&str, Value>) -> Value {
    match value {
        Value::String(text) => text
            .strip_prefix("{{")
            .and_then(|v| v.strip_suffix("}}"))
            .and_then(|key| variables.get(key))
            .cloned()
            .unwrap_or_else(|| value.clone()),
        Value::Array(values) => Value::Array(values.iter().map(|v| expand(v, variables)).collect()),
        Value::Object(values) => Value::Object(
            values
                .iter()
                .map(|(k, v)| (k.clone(), expand(v, variables)))
                .collect(),
        ),
        _ => value.clone(),
    }
}

pub(super) fn build_request(
    config: &CustomApiConfig,
    request: &ChatRequest,
) -> Result<Value, ProviderError> {
    config.validate()?;
    if request.image.is_some() && !config.vision {
        return Err(invalid("this model is not configured for screenshots"));
    }
    if request.tool_schema.as_ref().is_some_and(|v| !v.is_empty()) && !config.tools {
        return Err(invalid(
            "this endpoint is not configured for agent tool calls",
        ));
    }
    let text = request.memory_context.as_ref().map_or_else(
        || request.user_turn.clone(),
        |memory| format!("{memory}\n{}", request.user_turn),
    );
    let image = request
        .image
        .as_ref()
        .map(|image| STANDARD.encode(&image.jpeg_bytes));
    let definitions = request.tool_schema.as_deref().unwrap_or_default();
    let user_content = image.as_ref().map_or_else(|| json!(text), |image|
        json!([{"type":"text","text":text},{"type":"image_url","image_url":{"url":format!("data:image/jpeg;base64,{image}")}}]));
    let messages = json!([{"role":"system","content":request.system_prompt},{"role":"user","content":user_content}]);
    match config.format {
        CustomApiFormat::OpenAi => {
            let mut body = json!({"model":config.model,"messages":messages,"max_tokens":request.max_tokens,"stream":config.stream});
            if !definitions.is_empty() {
                body["tools"] = json!(definitions.iter().map(|tool| json!({"type":"function","function":{"name":tool.name,"description":tool.description,"parameters":tool.input_schema}})).collect::<Vec<_>>());
            }
            Ok(body)
        }
        CustomApiFormat::GeminiInteractions => {
            let mut input = vec![json!({"type":"text","text":text})];
            if let Some(image) = image {
                input.push(json!({"type":"image","data":image,"mime_type":"image/jpeg"}));
            }
            let mut body = json!({"model":config.model,"input":input,"system_instruction":request.system_prompt,
                "generation_config":{"max_output_tokens":request.max_tokens},"stream":config.stream,"store":false});
            if !definitions.is_empty() {
                body["tools"] = json!(definitions.iter().map(|tool| json!({"type":"function","name":tool.name,"description":tool.description,"parameters":tool.input_schema})).collect::<Vec<_>>());
            }
            Ok(body)
        }
        _ => {
            let tool_template = parse_template(&config.tool_template, TOOL_VARIABLES)?;
            let tools = definitions
                .iter()
                .map(|tool| {
                    expand(
                        &tool_template,
                        &BTreeMap::from([
                            ("tool_name", json!(tool.name)),
                            ("tool_description", json!(tool.description)),
                            ("tool_parameters", tool.input_schema.clone()),
                        ]),
                    )
                })
                .collect::<Vec<_>>();
            let variables = BTreeMap::from([
                ("model", json!(config.model)),
                ("system_prompt", json!(request.system_prompt)),
                ("user_text", json!(text)),
                ("max_tokens", json!(request.max_tokens)),
                ("messages", messages),
                ("tools", json!(tools)),
                ("image_base64", json!(image)),
                (
                    "image_data_url",
                    image.map_or(Value::Null, |v| {
                        json!(format!("data:image/jpeg;base64,{v}"))
                    }),
                ),
            ]);
            Ok(expand(
                &parse_template(&config.request_template, REQUEST_VARIABLES)?,
                &variables,
            ))
        }
    }
}

//! LLM Service module for AI Anywhere
//! Handles all AI API communication with OpenAI-compatible endpoints

use base64::{engine::general_purpose::STANDARD, Engine as _};
use futures_util::StreamExt;
use reqwest::multipart;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tauri::{AppHandle, Emitter};

use crate::config::{Configuration, GeminiVoice};
use crate::custom_tasks::CustomTasksManager;
use crate::history::HistoryManager;
use crate::operations::OperationType;
use crate::text::{extract_size_dimensions, normalize_transcription, process_llm_response};

/// Maximum estimated tokens allowed in a prompt (security limit)
/// This matches the frontend limit to provide defense in depth
const MAX_ESTIMATED_TOKENS: usize = 16000;

/// Token estimation correction factor (20% safety margin)
const TOKEN_CORRECTION_FACTOR: f64 = 1.20;

/// Estimates the number of tokens in a text string.
/// Uses word count * 1.33 * 1.20 as approximation (matches frontend logic).
fn estimate_tokens(text: &str) -> usize {
    if text.trim().is_empty() {
        return 0;
    }
    let words: usize = text.split_whitespace().count();
    ((words as f64) * 1.33 * TOKEN_CORRECTION_FACTOR).ceil() as usize
}

/// Validates that the prompt doesn't exceed the maximum token limit.
/// Returns an error message if validation fails.
fn validate_prompt_length(prompt: &str) -> Result<(), String> {
    let estimated_tokens = estimate_tokens(prompt);
    if estimated_tokens > MAX_ESTIMATED_TOKENS {
        return Err(format!(
            "Prompt too long (~{} estimated tokens). Maximum allowed: {} tokens.",
            estimated_tokens, MAX_ESTIMATED_TOKENS
        ));
    }
    Ok(())
}

/// LLM Request structure
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LlmRequest {
    pub operation_type: String,
    pub prompt: String,
    pub selected_text: Option<String>,
    pub options: HashMap<String, String>,
    pub audio_file_path: Option<String>,
}

/// LLM Response structure
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LlmResponse {
    pub success: bool,
    pub content: Option<String>,
    pub error: Option<String>,
    pub is_image: bool,
    pub image_url: Option<String>,
    pub is_audio: bool,
    pub audio_data: Option<Vec<u8>>,
    pub audio_format: Option<String>,
    pub audio_file_path: Option<String>,
}

impl Default for LlmResponse {
    fn default() -> Self {
        Self {
            success: false,
            content: None,
            error: None,
            is_image: false,
            image_url: None,
            is_audio: false,
            audio_data: None,
            audio_format: None,
            audio_file_path: None,
        }
    }
}

impl LlmResponse {
    pub fn success(content: String) -> Self {
        Self {
            success: true,
            content: Some(content),
            ..Default::default()
        }
    }

    pub fn error(message: String) -> Self {
        Self {
            success: false,
            error: Some(message),
            ..Default::default()
        }
    }

    pub fn image(url: String) -> Self {
        // `content` ends up in the history, so keep inline image data out of it
        let content = if url.starts_with("data:") {
            "Image generated successfully".to_string()
        } else {
            url.clone()
        };
        Self {
            success: true,
            content: Some(content),
            is_image: true,
            image_url: Some(url),
            ..Default::default()
        }
    }

    pub fn audio(file_path: String, format: String) -> Self {
        Self {
            success: true,
            content: Some("Audio generated successfully".to_string()),
            is_audio: true,
            audio_data: None, // No longer send raw bytes
            audio_format: Some(format),
            audio_file_path: Some(file_path),
            ..Default::default()
        }
    }
}

/// Streaming chunk event payload
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StreamingChunk {
    pub content: String,
    pub done: bool,
}

/// Models response from API
#[derive(Debug, Deserialize)]
pub struct ModelsResponse {
    pub data: Vec<ModelInfo>,
}

#[derive(Debug, Deserialize)]
pub struct ModelInfo {
    pub id: String,
}

/// LLM Service for API communication
pub struct LlmService {
    config: Configuration,
    client: reqwest::Client,
}

impl LlmService {
    pub fn new(config: Configuration) -> Self {
        let client = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(300))
            .build()
            .unwrap_or_default();

        Self { config, client }
    }

    /// Process an LLM request based on operation type
    pub async fn process_request(&self, request: LlmRequest) -> LlmResponse {
        // Validate prompt length (security check - defense in depth)
        if let Err(e) = validate_prompt_length(&request.prompt) {
            return LlmResponse::error(e);
        }

        // Try to parse as built-in operation type
        if let Ok(op_type) = serde_json::from_value::<OperationType>(json!(request.operation_type))
        {
            match op_type {
                OperationType::ImageGeneration => self.process_image_generation(&request).await,
                OperationType::SpeechToText => self.process_speech_to_text(&request).await,
                OperationType::TextToSpeech => self.process_text_to_speech(&request).await,
                _ => self.process_text_request(&request).await,
            }
        } else {
            // Assume it's a custom task (text-based)
            self.process_text_request(&request).await
        }
    }

    /// Check if an operation type supports streaming
    pub fn supports_streaming(operation_type: &str) -> bool {
        if let Ok(op_type) = serde_json::from_value::<OperationType>(json!(operation_type)) {
            !matches!(
                op_type,
                OperationType::ImageGeneration
                    | OperationType::SpeechToText
                    | OperationType::TextToSpeech
            )
        } else {
            // Custom tasks are text-based and support streaming
            true
        }
    }

    /// Process a streaming text request with real-time chunk emission
    pub async fn process_streaming_request(
        &self,
        request: &LlmRequest,
        app: &AppHandle,
        cancel_flag: Arc<AtomicBool>,
    ) -> LlmResponse {
        // Validate prompt length (security check - defense in depth)
        if let Err(e) = validate_prompt_length(&request.prompt) {
            return LlmResponse::error(e);
        }

        // Only text operations support streaming
        if !Self::supports_streaming(&request.operation_type) {
            return LlmResponse::error(
                "Streaming not supported for this operation type".to_string(),
            );
        }

        let operations = crate::operations::get_default_operations();

        // Try to find in default operations
        let mut system_prompt = String::new();

        // Check if it's a built-in operation
        if let Ok(op_type) = serde_json::from_value::<OperationType>(json!(request.operation_type))
        {
            if let Some(op) = operations.iter().find(|op| op.operation_type == op_type) {
                system_prompt = op.system_prompt.clone();
            }
        }

        // If not found, check custom tasks
        if system_prompt.is_empty() {
            if let Ok(Some(task)) = CustomTasksManager::get(&request.operation_type) {
                system_prompt = task.system_prompt.clone();
            } else if system_prompt.is_empty() {
                // Fallback or error if not found
                return LlmResponse::error("Unknown operation type".to_string());
            }
        }
        for (key, value) in &request.options {
            system_prompt = system_prompt.replace(&format!("{{{}}}", key), value);
        }

        // Build user prompt
        let user_prompt = if let Some(ref selected_text) = request.selected_text {
            if !selected_text.is_empty() {
                format!("{}\n\nText to process:\n{}", request.prompt, selected_text)
            } else {
                request.prompt.clone()
            }
        } else {
            request.prompt.clone()
        };

        // Build request body with streaming enabled
        let body = json!({
            "model": self.config.llm_model,
            "messages": [
                {"role": "system", "content": system_prompt},
                {"role": "user", "content": user_prompt}
            ],
            "max_tokens": 4096,
            "temperature": 0.6,
            "stream": true
        });

        let url = self.build_api_url("/chat/completions");

        if self.config.enable_debug_logging {
            println!("--- LLM Streaming Request ---");
            println!("Config API Base URL: {}", self.config.api_base_url);
            println!("Final URL: POST {}", url);
            println!("Model: {}", self.config.llm_model);
            println!("-------------------");
        }

        let api_key = self.config.get_api_key();
        if api_key.is_empty() {
            return LlmResponse::error(
                "API key is empty. Please configure your API key in settings.".to_string(),
            );
        }

        let response = self
            .client
            .post(&url)
            .header("Authorization", format!("Bearer {}", api_key))
            .header("Content-Type", "application/json")
            .json(&body)
            .send()
            .await;

        match response {
            Ok(resp) => {
                let status = resp.status();
                if self.config.enable_debug_logging {
                    println!("--- LLM Streaming Response ---");
                    println!("Status: {}", status);
                }

                if !status.is_success() {
                    let error_text = resp.text().await.unwrap_or_default();
                    if self.config.enable_debug_logging {
                        println!("Error Body: {}", error_text);
                        println!("--------------------");
                    }
                    return LlmResponse::error(format!("API Error: {}", error_text));
                }

                // Process the streaming response
                let mut full_content = String::new();
                let mut stream = resp.bytes_stream();
                let mut buffer = String::new(); // Buffer for incomplete SSE lines

                while let Some(chunk_result) = stream.next().await {
                    // Check if cancelled
                    if cancel_flag.load(Ordering::Relaxed) {
                        // Emit cancelled event
                        let _ = app.emit("llm-stream-cancelled", ());
                        return LlmResponse::error("Request cancelled".to_string());
                    }

                    match chunk_result {
                        Ok(chunk) => {
                            let chunk_str = String::from_utf8_lossy(&chunk);
                            buffer.push_str(&chunk_str);

                            // Process complete lines from buffer
                            while let Some(newline_pos) = buffer.find('\n') {
                                let line = buffer[..newline_pos].trim_end_matches('\r').to_string();
                                buffer = buffer[newline_pos + 1..].to_string();

                                if line.starts_with("data: ") {
                                    let data = &line[6..];

                                    if data == "[DONE]" {
                                        // Emit final done event
                                        let _ = app.emit(
                                            "llm-stream-chunk",
                                            StreamingChunk {
                                                content: String::new(),
                                                done: true,
                                            },
                                        );
                                        continue;
                                    }

                                    // Parse JSON data
                                    if let Ok(json) = serde_json::from_str::<Value>(data) {
                                        if let Some(content) =
                                            json["choices"][0]["delta"]["content"].as_str()
                                        {
                                            full_content.push_str(content);

                                            // Emit chunk event
                                            let _ = app.emit(
                                                "llm-stream-chunk",
                                                StreamingChunk {
                                                    content: content.to_string(),
                                                    done: false,
                                                },
                                            );
                                        }
                                    }
                                }
                            }
                        }
                        Err(e) => {
                            if self.config.enable_debug_logging {
                                println!("Stream error: {}", e);
                            }
                            return LlmResponse::error(format!("Stream error: {}", e));
                        }
                    }
                }

                if self.config.enable_debug_logging {
                    println!("Full streamed content length: {}", full_content.len());
                    println!("--------------------");
                }

                let processed = process_llm_response(&full_content);
                LlmResponse::success(processed)
            }
            Err(e) => {
                if self.config.enable_debug_logging {
                    println!("Request Failed: {}", e);
                    println!("--------------------");
                }
                LlmResponse::error(format!("Request failed: {}", e))
            }
        }
    }

    /// Build the correct API URL for the given endpoint path
    fn build_api_url(&self, endpoint: &str) -> String {
        let base = self.config.api_base_url.trim_end_matches('/');

        // Check if the base URL already ends with /v1 or similar API version
        // If not, and it doesn't already contain the endpoint, add /v1
        let needs_v1 = !base.ends_with("/v1")
            && !base.ends_with("/v1/")
            && !base.contains("/chat/")
            && !base.contains("/images/")
            && !base.contains("/audio/")
            && !base.contains("/models");

        if needs_v1 {
            format!("{}/v1{}", base, endpoint)
        } else {
            format!("{}{}", base, endpoint)
        }
    }

    /// Process text-based requests (chat completions)
    async fn process_text_request(&self, request: &LlmRequest) -> LlmResponse {
        let operations = crate::operations::get_default_operations();

        let mut system_prompt = String::new();

        // Check if it's a built-in operation
        if let Ok(op_type) = serde_json::from_value::<OperationType>(json!(request.operation_type))
        {
            if let Some(op) = operations.iter().find(|op| op.operation_type == op_type) {
                system_prompt = op.system_prompt.clone();
            }
        }

        // If not found, check custom tasks
        if system_prompt.is_empty() {
            if let Ok(Some(task)) = CustomTasksManager::get(&request.operation_type) {
                system_prompt = task.system_prompt.clone();
            } else if system_prompt.is_empty() {
                return LlmResponse::error("Unknown operation type".to_string());
            }
        }

        // Build system prompt with options
        for (key, value) in &request.options {
            system_prompt = system_prompt.replace(&format!("{{{}}}", key), value);
        }

        // Build user prompt
        let user_prompt = if let Some(ref selected_text) = request.selected_text {
            if !selected_text.is_empty() {
                format!("{}\n\nText to process:\n{}", request.prompt, selected_text)
            } else {
                request.prompt.clone()
            }
        } else {
            request.prompt.clone()
        };

        // Build request body
        let body = json!({
            "model": self.config.llm_model,
            "messages": [
                {"role": "system", "content": system_prompt},
                {"role": "user", "content": user_prompt}
            ],
            "max_tokens": 4096,
            "temperature": 0.6
        });

        let url = self.build_api_url("/chat/completions");

        if self.config.enable_debug_logging {
            println!("--- LLM Request ---");
            println!("Config API Base URL: {}", self.config.api_base_url);
            println!("Final URL: POST {}", url);
            println!("Model: {}", self.config.llm_model);
            println!(
                "API Key (first 8 chars): {}...",
                self.config
                    .get_api_key()
                    .chars()
                    .take(8)
                    .collect::<String>()
            );
            println!(
                "Body: {}",
                serde_json::to_string_pretty(&body).unwrap_or_default()
            );
            println!("-------------------");
        }

        let api_key = self.config.get_api_key();
        if api_key.is_empty() {
            return LlmResponse::error(
                "API key is empty. Please configure your API key in settings.".to_string(),
            );
        }

        let response = self
            .client
            .post(&url)
            .header("Authorization", format!("Bearer {}", api_key))
            .header("Content-Type", "application/json")
            .json(&body)
            .send()
            .await;

        match response {
            Ok(resp) => {
                let status = resp.status();
                if self.config.enable_debug_logging {
                    println!("--- LLM Response ---");
                    println!("Status: {}", status);
                }

                if !status.is_success() {
                    let error_text = resp.text().await.unwrap_or_default();
                    if self.config.enable_debug_logging {
                        println!("Error Body: {}", error_text);
                        println!("--------------------");
                    }
                    return LlmResponse::error(format!("API Error: {}", error_text));
                }

                let text = resp.text().await.unwrap_or_default();
                if self.config.enable_debug_logging {
                    println!("Body: {}", text);
                    println!("--------------------");
                }

                let json: Result<Value, _> = serde_json::from_str(&text);
                match json {
                    Ok(data) => {
                        if let Some(content) = data["choices"][0]["message"]["content"].as_str() {
                            let processed = process_llm_response(content);
                            LlmResponse::success(processed)
                        } else {
                            LlmResponse::error("No content in response".to_string())
                        }
                    }
                    Err(e) => LlmResponse::error(format!("Failed to parse response: {}", e)),
                }
            }
            Err(e) => {
                if self.config.enable_debug_logging {
                    println!("Request Failed: {}", e);
                    println!("--------------------");
                }
                LlmResponse::error(format!("Request failed: {}", e))
            }
        }
    }

    /// Process image generation requests
    async fn process_image_generation(&self, request: &LlmRequest) -> LlmResponse {
        // Check if an image model is configured
        if self.config.image_model.is_empty() {
            return LlmResponse::error(
                "No Image Generation model configured. Please select an Image model in Settings > Models."
                    .to_string(),
            );
        }

        let size_string = request
            .options
            .get("size")
            .map(|s| s.as_str())
            .unwrap_or("512x512");
        let size = extract_size_dimensions(size_string);
        let style = request
            .options
            .get("style")
            .map(|s| s.as_str())
            .unwrap_or("vivid");

        let model = &self.config.image_model;

        let body = json!({
            "model": model,
            "prompt": request.prompt,
            "size": size,
            "style": style,
            "response_format": "url",
            "n": 1
        });

        let url = self.build_api_url("/images/generations");

        if self.config.enable_debug_logging {
            println!("--- Image Generation Request ---");
            println!("Config API Base URL: {}", self.config.api_base_url);
            println!("Final URL: POST {}", url);
            println!(
                "Body: {}",
                serde_json::to_string_pretty(&body).unwrap_or_default()
            );
            println!("------------------------------");
        }

        let response = self
            .client
            .post(&url)
            .header(
                "Authorization",
                format!("Bearer {}", self.config.get_api_key()),
            )
            .header("Content-Type", "application/json")
            .json(&body)
            .send()
            .await;

        match response {
            Ok(resp) => {
                let status = resp.status();
                if self.config.enable_debug_logging {
                    println!("--- Image Generation Response ---");
                    println!("Status: {}", status);
                }

                if !status.is_success() {
                    let error_text = resp.text().await.unwrap_or_default();
                    if self.config.enable_debug_logging {
                        println!("Error Body: {}", error_text);
                        println!("-------------------------------");
                    }
                    return LlmResponse::error(format!(
                        "Image Generation Error (status {}): {}",
                        status.as_u16(),
                        if error_text.is_empty() {
                            status.canonical_reason().unwrap_or("Unknown error")
                        } else {
                            &error_text
                        }
                    ));
                }

                let text = resp.text().await.unwrap_or_default();
                if self.config.enable_debug_logging {
                    println!("Body: {}", text);
                    println!("-------------------------------");
                }

                let json: Result<Value, _> = serde_json::from_str(&text);
                match json {
                    Ok(data) => {
                        if let Some(url) = parse_image_url(&data) {
                            LlmResponse::image(url)
                        } else {
                            let preview: String = text.chars().take(300).collect();
                            LlmResponse::error(format!("No image in response: {}", preview))
                        }
                    }
                    Err(e) => LlmResponse::error(format!("Failed to parse response: {}", e)),
                }
            }
            Err(e) => {
                if self.config.enable_debug_logging {
                    println!("Request Failed: {}", e);
                    println!("-------------------------------");
                }
                LlmResponse::error(format!("Request failed: {}", e))
            }
        }
    }

    /// Process speech-to-text (audio transcription) requests
    async fn process_speech_to_text(&self, request: &LlmRequest) -> LlmResponse {
        let audio_path = match &request.audio_file_path {
            Some(path) if Path::new(path).exists() => path,
            _ => return LlmResponse::error("Audio file not found or not specified".to_string()),
        };

        // Check if an audio/STT model is configured
        if self.config.audio_model.is_empty() {
            return LlmResponse::error(
                "No Speech-to-Text model configured. Please select an Audio model in Settings > Models."
                    .to_string(),
            );
        }

        let model = &self.config.audio_model;

        let language = request
            .options
            .get("language")
            .map(|s| s.as_str())
            .unwrap_or("auto");

        // Read file for multipart upload
        let file_bytes = match std::fs::read(audio_path) {
            Ok(bytes) => bytes,
            Err(e) => return LlmResponse::error(format!("Failed to read audio file: {}", e)),
        };

        let file_name = Path::new(audio_path)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("audio.mp3")
            .to_string();

        let file_part = multipart::Part::bytes(file_bytes)
            .file_name(file_name)
            .mime_str("audio/mpeg")
            .unwrap();

        let mut form = multipart::Form::new()
            .part("file", file_part)
            .text("model", model.to_string())
            .text("response_format", "text");

        if language != "auto" && !language.is_empty() {
            form = form.text("language", language.to_string());
        }

        let url = self.build_api_url("/audio/transcriptions");

        if self.config.enable_debug_logging {
            println!("--- Speech to Text Request ---");
            println!("Config API Base URL: {}", self.config.api_base_url);
            println!("Final URL: POST {}", url);
            println!("Model: {}", model);
            println!("(Multipart form data not logged)");
            println!("------------------------------");
        }

        let response = self
            .client
            .post(&url)
            .header(
                "Authorization",
                format!("Bearer {}", self.config.get_api_key()),
            )
            .multipart(form)
            .send()
            .await;

        match response {
            Ok(resp) => {
                let status = resp.status();
                if self.config.enable_debug_logging {
                    println!("--- Speech to Text Response ---");
                    println!("Status: {}", status);
                }

                if !status.is_success() {
                    let error_text = resp.text().await.unwrap_or_default();
                    if self.config.enable_debug_logging {
                        println!("Error Body: {}", error_text);
                        println!("-------------------------------");
                    }
                    return LlmResponse::error(format!(
                        "Transcription Error (status {}): {}",
                        status.as_u16(),
                        if error_text.is_empty() {
                            status.canonical_reason().unwrap_or("Unknown error")
                        } else {
                            &error_text
                        }
                    ));
                }

                let text = resp.text().await.unwrap_or_default();
                if self.config.enable_debug_logging {
                    println!("Body: {}", text);
                    println!("-------------------------------");
                }

                // Try to parse as JSON first (some APIs return JSON)
                if let Ok(json) = serde_json::from_str::<Value>(&text) {
                    if let Some(transcript) = json["text"].as_str() {
                        let normalized = normalize_transcription(transcript);
                        return LlmResponse::success(normalized);
                    }
                }

                // Otherwise treat as plain text
                let normalized = normalize_transcription(&text);
                LlmResponse::success(normalized)
            }
            Err(e) => {
                if self.config.enable_debug_logging {
                    println!("Request Failed: {}", e);
                    println!("-------------------------------");
                }
                LlmResponse::error(format!("Request failed: {}", e))
            }
        }
    }

    /// Process text-to-speech requests
    async fn process_text_to_speech(&self, request: &LlmRequest) -> LlmResponse {
        if request.prompt.trim().is_empty() {
            return LlmResponse::error("Text prompt is required for Text to Speech".to_string());
        }

        // Always use the model from Settings. Older history entries may still carry
        // a "model" option, which is intentionally ignored.
        let model = &self.config.tts_model;

        // Check if a TTS model is configured
        if model.is_empty() {
            return LlmResponse::error(
                "No Text-to-Speech model configured. Please select a TTS model in Settings > Models."
                    .to_string(),
            );
        }

        let body = build_tts_body(
            model,
            &request.prompt,
            &request.options,
            &self.config.gemini_voices,
        );

        let (bytes, requested) = match self.request_speech(body).await {
            Ok(audio) => audio,
            Err(e) => {
                if self.config.enable_debug_logging {
                    println!("{}", e);
                    println!("-------------------------------");
                }
                return LlmResponse::error(e);
            }
        };
        let format = audio_format(&bytes, &requested);

        // Save audio to media folder and return file path
        match HistoryManager::save_audio(&bytes, format) {
            Ok(file_path) => {
                if self.config.enable_debug_logging {
                    println!("Saved audio to: {}", file_path);
                }
                LlmResponse::audio(file_path, format.to_string())
            }
            Err(e) => {
                if self.config.enable_debug_logging {
                    println!("Failed to save audio: {}", e);
                }
                LlmResponse::error(format!("Failed to save audio: {}", e))
            }
        }
    }

    /// Send a speech request. Returns the audio and the `response_format` that produced it.
    async fn request_speech(&self, mut body: Value) -> Result<(Vec<u8>, String), String> {
        let url = self.build_api_url("/audio/speech");

        loop {
            if self.config.enable_debug_logging {
                println!("--- Text to Speech Request ---");
                println!("Config API Base URL: {}", self.config.api_base_url);
                println!("Final URL: POST {}", url);
                println!(
                    "Body: {}",
                    serde_json::to_string_pretty(&body).unwrap_or_default()
                );
                println!("------------------------------");
            }

            let response = self
                .client
                .post(&url)
                .header(
                    "Authorization",
                    format!("Bearer {}", self.config.get_api_key()),
                )
                .header("Content-Type", "application/json")
                .json(&body)
                .send()
                .await
                .map_err(|e| format!("Request failed: {}", e))?;

            let status = response.status();
            if self.config.enable_debug_logging {
                println!("--- Text to Speech Response ---");
                println!("Status: {}", status);
            }

            if status.is_success() {
                let bytes = response
                    .bytes()
                    .await
                    .map_err(|e| format!("Failed to read audio data: {}", e))?;
                if self.config.enable_debug_logging {
                    println!("Received {} bytes of audio data", bytes.len());
                    println!("-------------------------------");
                }
                let format = body["response_format"].as_str().unwrap_or("mp3");
                return Ok((bytes.to_vec(), format.to_string()));
            }

            let error_text = response.text().await.unwrap_or_default();
            if self.config.enable_debug_logging {
                println!("Error Body: {}", error_text);
                println!("-------------------------------");
            }

            // Gemini models under other aliases also reject compressed formats
            if status == reqwest::StatusCode::BAD_REQUEST
                && error_text.contains("response_format")
                && body["response_format"] != "wav"
            {
                body["response_format"] = json!("wav");
                continue;
            }

            return Err(format!(
                "TTS Error (status {}): {}",
                status.as_u16(),
                if error_text.is_empty() {
                    status.canonical_reason().unwrap_or("Unknown error")
                } else {
                    &error_text
                }
            ));
        }
    }

    /// Fetch available models from API
    pub async fn get_models(&self) -> Result<ModelsResponse, String> {
        let url = self.build_api_url("/models");

        if self.config.enable_debug_logging {
            println!("--- Fetching Models ---");
            println!("Config API Base URL: {}", self.config.api_base_url);
            println!("Final URL: GET {}", url);
            println!("-----------------------");
        }

        let response = self
            .client
            .get(&url)
            .header(
                "Authorization",
                format!("Bearer {}", self.config.get_api_key()),
            )
            .send()
            .await
            .map_err(|e| format!("Request failed: {}", e))?;

        let status = response.status();
        if !status.is_success() {
            let error_text = response.text().await.unwrap_or_default();
            if self.config.enable_debug_logging {
                println!("--- Models Response Error ---");
                println!("Status: {}", status);
                println!("Error: {}", error_text);
                println!("-----------------------------");
            }
            return Err(format!(
                "Failed to fetch models ({}): {}",
                status, error_text
            ));
        }

        response
            .json::<ModelsResponse>()
            .await
            .map_err(|e| format!("Failed to parse models: {}", e))
    }

    /// Discover the voices offered by the server (there is no standard endpoint).
    /// `Ok(empty)` means no voice list is offered; `Err` means we could not tell.
    pub async fn get_voices(&self) -> Result<Vec<String>, String> {
        let mut temporary_error = None;

        // Mistral paginates with a small default, hence the explicit limit first
        for endpoint in ["/audio/voices?limit=200", "/audio/voices", "/voices"] {
            let url = self.build_api_url(endpoint);

            if self.config.enable_debug_logging {
                println!("--- Fetching Voices ---");
                println!("Final URL: GET {}", url);
            }

            // Network errors and timeouts abort: the other candidates share the server
            let response = self
                .client
                .get(&url)
                .header(
                    "Authorization",
                    format!("Bearer {}", self.config.get_api_key()),
                )
                .timeout(std::time::Duration::from_secs(10))
                .send()
                .await
                .map_err(|e| format!("Request failed: {}", e))?;

            let status = response.status();
            if self.config.enable_debug_logging {
                println!("Status: {}", status);
            }

            if status.is_success() {
                let text = response
                    .text()
                    .await
                    .map_err(|e| format!("Request failed: {}", e))?;
                let voices = serde_json::from_str::<Value>(&text)
                    .map(|json| parse_voices(&json))
                    .unwrap_or_default();
                if !voices.is_empty() {
                    return Ok(voices);
                }
            } else if is_temporary_failure(status) {
                temporary_error = Some(format!("Failed to fetch voices ({})", status));
            }
        }

        match temporary_error {
            Some(e) => Err(e),
            None => Ok(Vec::new()),
        }
    }

    /// Fetch Google's voices through LiteLLM's Gemini pass-through
    pub async fn get_gemini_voices(&self) -> Result<Vec<GeminiVoice>, String> {
        let url = gemini_voices_url(&self.config.api_base_url);
        let mut voices: Vec<GeminiVoice> = Vec::new();
        let mut page_token = String::new();

        for _ in 0..10 {
            if self.config.enable_debug_logging {
                println!("--- Fetching Gemini Voices ---");
                println!("Final URL: GET {}", url);
            }

            let mut query = vec![("page_size", "1000")];
            if !page_token.is_empty() {
                query.push(("page_token", page_token.as_str()));
            }

            // LiteLLM reads its own key from Google's header
            let response = self
                .client
                .get(&url)
                .query(&query)
                .header("x-goog-api-key", self.config.get_api_key())
                .timeout(std::time::Duration::from_secs(10))
                .send()
                .await
                .map_err(|e| format!("Request failed: {}", e))?;

            let status = response.status();
            if self.config.enable_debug_logging {
                println!("Status: {}", status);
            }
            if !status.is_success() {
                return Err(format!("Failed to fetch Gemini voices ({})", status));
            }

            let json: Value = response
                .json()
                .await
                .map_err(|e| format!("Failed to parse Gemini voices: {}", e))?;
            for voice in parse_gemini_voices(&json) {
                if !voices.iter().any(|v| v.id == voice.id) {
                    voices.push(voice);
                }
            }

            page_token = ["next_page_token", "nextPageToken"]
                .iter()
                .find_map(|key| json.get(key)?.as_str())
                .unwrap_or_default()
                .to_string();
            if page_token.is_empty() {
                break;
            }
        }

        // The API is in beta: an unreadable answer must not replace the saved list
        if voices.is_empty() {
            return Err("No Gemini voices in the response".to_string());
        }
        Ok(voices)
    }

    /// Test API connection
    pub async fn test_connection(&self) -> Result<(), String> {
        self.get_models().await?;
        Ok(())
    }
}

fn is_gemini_model(model: &str) -> bool {
    model.to_lowercase().contains("gemini")
}

/// Build the body of a speech request
fn build_tts_body(
    model: &str,
    input: &str,
    options: &HashMap<String, String>,
    gemini_voices: &[GeminiVoice],
) -> Value {
    let option = |key: &str| options.get(key).map(|s| s.as_str());
    let voice = option("voice").unwrap_or("alloy");

    // Google only returns wav/pcm, has no speed setting and detects the language itself
    if is_gemini_model(model) {
        return json!({
            "model": model,
            "input": input,
            "voice": gemini_voice(voice, gemini_voices),
            "response_format": "wav"
        });
    }

    let speed: f32 = option("speed")
        .and_then(|s| s.parse::<f32>().ok())
        .unwrap_or(1.0_f32)
        .clamp(0.25_f32, 2.0_f32);

    json!({
        "model": model,
        "input": input,
        "voice": voice,
        "response_format": option("format").unwrap_or("mp3"),
        "speed": speed,
        "language": option("language").unwrap_or("pt")
    })
}

/// Regional voices (id prefixed by their language) need the language code. Studio
/// voices are multilingual and must be sent as a plain name.
fn gemini_voice(id: &str, voices: &[GeminiVoice]) -> Value {
    let lower_id = id.to_lowercase();
    let regional = voices.iter().find(|v| {
        v.id == id
            && !v.language_code.is_empty()
            && lower_id.starts_with(&format!("{}-", v.language_code.to_lowercase()))
    });
    match regional {
        Some(v) => json!({"name": id, "language_code": v.language_code}),
        None => json!(id),
    }
}

/// The format of the audio actually received, which may differ from the one requested
fn audio_format<'a>(bytes: &[u8], requested: &'a str) -> &'a str {
    if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WAVE".as_slice()) {
        "wav"
    } else {
        requested
    }
}

/// LiteLLM serves the pass-through at the gateway root, not under /v1
fn gemini_voices_url(base: &str) -> String {
    let base = base.trim_end_matches('/');
    let root = base.strip_suffix("/v1").unwrap_or(base);
    format!("{}/gemini/v1beta/voices", root)
}

/// Extract the prebuilt voices from a page of Google's voice list
fn parse_gemini_voices(json: &Value) -> Vec<GeminiVoice> {
    let voices = json["voices"].as_array().into_iter().flatten();
    voices
        .filter_map(|entry| {
            let text = |key: &str| entry[key].as_str().unwrap_or_default().trim().to_string();
            let kind = text("type");
            let voice = GeminiVoice {
                id: text("id"),
                language_code: text("language_code"),
                name: text("display_name"),
                gender: text("gender"),
            };
            let prebuilt = kind.is_empty() || kind.eq_ignore_ascii_case("prebuilt");
            (prebuilt && !voice.id.is_empty()).then_some(voice)
        })
        .collect()
}

/// Get the generated image as a URL. Servers may ignore `response_format` and
/// return the image inline (`b64_json`), which becomes a `data:` URL.
fn parse_image_url(json: &Value) -> Option<String> {
    let image = &json["data"][0];
    let text = |key: &str| image[key].as_str().map(str::trim).filter(|s| !s.is_empty());

    if let Some(url) = text("url") {
        return Some(url.to_string());
    }

    let data = text("b64_json")?;
    if data.starts_with("data:") {
        return Some(data.to_string());
    }
    // Recognise the format from the encoded magic bytes
    let mime = if data.starts_with("/9j/") {
        "image/jpeg"
    } else if data.starts_with("UklGR") {
        "image/webp"
    } else {
        "image/png"
    };
    Some(format!("data:{};base64,{}", mime, data))
}

/// Get the bytes of a generated image from its http(s) or `data:` URL
pub async fn fetch_image_bytes(image_url: &str) -> Result<Vec<u8>, String> {
    let bytes = if image_url.starts_with("data:") {
        decode_data_url(image_url)?
    } else {
        let client = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(60))
            .build()
            .map_err(|e| format!("Failed to create HTTP client: {}", e))?;

        let response = client
            .get(image_url)
            .send()
            .await
            .map_err(|e| format!("Failed to download image: {}", e))?;

        let status = response.status();
        if !status.is_success() {
            let error_text = response.text().await.unwrap_or_default();
            return Err(format!(
                "Download failed with status {}: {}",
                status, error_text
            ));
        }

        response
            .bytes()
            .await
            .map_err(|e| format!("Failed to read image bytes: {}", e))?
            .to_vec()
    };

    if bytes.is_empty() {
        return Err("Downloaded image is empty".to_string());
    }
    Ok(bytes)
}

fn decode_data_url(url: &str) -> Result<Vec<u8>, String> {
    let (_, data) = url
        .split_once(";base64,")
        .ok_or_else(|| "Unsupported image data URL".to_string())?;
    let data: String = data.split_whitespace().collect();
    STANDARD
        .decode(data)
        .map_err(|e| format!("Failed to decode image data: {}", e))
}

/// Whether a non-2xx status is an auth/temporary failure rather than "not offered"
fn is_temporary_failure(status: reqwest::StatusCode) -> bool {
    matches!(status.as_u16(), 401 | 403 | 408 | 429) || status.is_server_error()
}

/// Extract voice names from the various shapes returned by voice list endpoints
fn parse_voices(json: &Value) -> Vec<String> {
    let list = json.as_array().or_else(|| {
        ["voices", "items", "data"]
            .iter()
            .find_map(|key| json.get(key)?.as_array())
    });

    let mut voices: Vec<String> = Vec::new();
    for entry in list.into_iter().flatten() {
        let name = match entry {
            Value::String(s) => Some(s.trim()).filter(|s| !s.is_empty()),
            // "slug" first: Mistral's "id" is an opaque UUID
            _ => ["slug", "id", "voice_id", "name"].iter().find_map(|key| {
                let s = entry.get(key)?.as_str()?.trim();
                (!s.is_empty()).then_some(s)
            }),
        };
        if let Some(name) = name {
            if !voices.iter().any(|v| v == name) {
                voices.push(name.to_string());
            }
        }
    }
    voices
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::sync::mpsc::{channel, Receiver};

    #[test]
    fn test_parse_voices_mistral() {
        let json = json!({"items": [{"id": "0a1b", "slug": "fr_marie_neutral", "name": "Marie"}], "page": 1, "total": 30});
        assert_eq!(parse_voices(&json), vec!["fr_marie_neutral"]);
    }

    #[test]
    fn test_parse_voices_kokoro() {
        let json = json!({"voices": [{"id": "af_bella", "name": "af_bella"}], "default_voice": "af_bella"});
        assert_eq!(parse_voices(&json), vec!["af_bella"]);
    }

    #[test]
    fn test_parse_voices_vllm_omni() {
        let json = json!({"voices": ["aiden", "dylan"], "uploaded_voices": []});
        assert_eq!(parse_voices(&json), vec!["aiden", "dylan"]);
    }

    #[test]
    fn test_parse_voices_root_array_and_dedupe() {
        let json = json!([" b ", "a", "b", {"voice_id": "a"}, {"slug": "", "name": "c"}]);
        assert_eq!(parse_voices(&json), vec!["b", "a", "c"]);
    }

    #[test]
    fn test_parse_voices_garbage() {
        for json in [
            json!(null),
            json!("alloy"),
            json!({}),
            json!({"voices": "alloy"}),
            json!({"data": []}),
            json!([1, null, "  ", {}, {"id": 5}]),
        ] {
            assert!(parse_voices(&json).is_empty(), "{}", json);
        }
    }

    #[test]
    fn test_parse_image_url() {
        let parse = |image: Value| parse_image_url(&json!({ "data": [image] }));
        let some = |s: &str| Some(s.to_string());

        assert_eq!(
            parse(json!({"url": "https://x/a.png", "b64_json": null})),
            some("https://x/a.png")
        );
        assert_eq!(
            parse(json!({"url": null, "b64_json": "iVBORw0K"})),
            some("data:image/png;base64,iVBORw0K")
        );
        assert_eq!(
            parse(json!({"url": "", "b64_json": "/9j/4AAQ"})),
            some("data:image/jpeg;base64,/9j/4AAQ")
        );
        assert_eq!(
            parse(json!({"b64_json": "data:image/webp;base64,UklGRg=="})),
            some("data:image/webp;base64,UklGRg==")
        );
        assert_eq!(parse(json!({"url": null, "b64_json": null})), None);
        assert_eq!(parse_image_url(&json!({"data": []})), None);
    }

    #[test]
    fn test_decode_data_url() {
        assert_eq!(
            decode_data_url("data:image/png;base64,aGVs\nbG8=").unwrap(),
            b"hello"
        );
        assert!(decode_data_url("data:image/png;base64,***").is_err());
        assert!(decode_data_url("data:text/plain,hello").is_err());
    }

    #[test]
    fn test_inline_image_stays_out_of_content() {
        let response = LlmResponse::image("data:image/png;base64,iVBORw0K".to_string());
        assert!(!response.content.unwrap().contains("base64"));
        assert!(response.image_url.unwrap().starts_with("data:"));
    }

    #[test]
    fn test_is_temporary_failure() {
        let temporary = |code| is_temporary_failure(reqwest::StatusCode::from_u16(code).unwrap());
        for code in [401, 403, 408, 429, 500, 502, 503] {
            assert!(temporary(code), "{}", code);
        }
        for code in [400, 404, 405, 422] {
            assert!(!temporary(code), "{}", code);
        }
    }

    fn gemini(id: &str, language_code: &str) -> GeminiVoice {
        GeminiVoice {
            id: id.to_string(),
            language_code: language_code.to_string(),
            name: String::new(),
            gender: String::new(),
        }
    }

    fn tts_options(voice: &str) -> HashMap<String, String> {
        [
            ("voice", voice),
            ("speed", "9"),
            ("format", "opus"),
            ("language", "en"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
    }

    #[test]
    fn test_is_gemini_model() {
        assert!(is_gemini_model("gemini-tts-fast"));
        assert!(is_gemini_model("vertex/Gemini-TTS"));
        assert!(!is_gemini_model("tts-1-hd"));
    }

    #[test]
    fn test_build_tts_body_gemini() {
        let voices = [gemini("Kore", "en-US"), gemini("pt-br-training-9", "pt-BR")];
        let body = |voice| build_tts_body("gemini-tts-fast", "Oi", &tts_options(voice), &voices);
        let expected = |voice: Value| json!({"model": "gemini-tts-fast", "input": "Oi", "voice": voice, "response_format": "wav"});

        // Plain name when not cached, and for multilingual voices despite their language
        assert_eq!(body("Puck"), expected(json!("Puck")));
        assert_eq!(body("Kore"), expected(json!("Kore")));
        assert_eq!(
            body("pt-br-training-9"),
            expected(json!({"name": "pt-br-training-9", "language_code": "pt-BR"}))
        );
    }

    #[test]
    fn test_build_tts_body_other_models() {
        let voices = [gemini("pt-br-training-9", "pt-BR")];
        assert_eq!(
            build_tts_body("tts-1", "Hi", &tts_options("pt-br-training-9"), &voices),
            json!({"model": "tts-1", "input": "Hi", "voice": "pt-br-training-9", "response_format": "opus", "speed": 2.0, "language": "en"})
        );
        assert_eq!(
            build_tts_body("tts-1", "Hi", &HashMap::new(), &[]),
            json!({"model": "tts-1", "input": "Hi", "voice": "alloy", "response_format": "mp3", "speed": 1.0, "language": "pt"})
        );
    }

    #[test]
    fn test_audio_format() {
        assert_eq!(audio_format(b"RIFF\0\0\0\0WAVEfmt ", "mp3"), "wav");
        assert_eq!(audio_format(b"RIFF\0\0\0\0WEBP", "mp3"), "mp3");
        assert_eq!(audio_format(b"ID3", "mp3"), "mp3");
        assert_eq!(audio_format(b"", "wav"), "wav");
    }

    #[test]
    fn test_gemini_voices_url() {
        let expected = "http://host:4000/gemini/v1beta/voices";
        for base in [
            "http://host:4000",
            "http://host:4000/",
            "http://host:4000/v1",
            "http://host:4000/v1/",
        ] {
            assert_eq!(gemini_voices_url(base), expected, "{}", base);
        }
    }

    #[test]
    fn test_parse_gemini_voices() {
        // First entry as returned by Google through LiteLLM
        let json = json!({"voices": [
            {"id": "pt-br-advisor-1", "type": "prebuilt", "display_name": "Authoritative Advisor 1", "language_code": "pt-BR", "region_code": "BR", "accent": "Brazilian Portuguese", "persona": "High-Trust Advisor / Authoritative Advisor (Lawyer)", "context": "Enterprise Agent", "gender": "female", "pitch": "medium", "description": "41-year-old Lawyer from Brazil."},
            {"id": "Kore"},
            {"id": "mine", "type": "prompted"},
            {"id": " "},
            {},
            "Puck"
        ]});
        assert_eq!(
            parse_gemini_voices(&json),
            vec![
                GeminiVoice {
                    name: "Authoritative Advisor 1".to_string(),
                    gender: "female".to_string(),
                    ..gemini("pt-br-advisor-1", "pt-BR")
                },
                gemini("Kore", ""),
            ]
        );
        assert!(parse_gemini_voices(&json!({"voices": "Kore"})).is_empty());
        assert!(parse_gemini_voices(&json!(null)).is_empty());
    }

    /// Answer one connection per response, reporting each request received
    fn mock_server(responses: Vec<(u16, &'static str)>) -> (LlmService, Receiver<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let config = Configuration {
            api_base_url: format!("http://{}/v1", listener.local_addr().unwrap()),
            plaintext_api_key: Some("test-key".to_string()),
            ..Default::default()
        };
        let (sender, requests) = channel();

        std::thread::spawn(move || {
            for (status, body) in responses {
                let mut reader = BufReader::new(listener.accept().unwrap().0);
                let mut request = String::new();
                let mut length = 0;
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
                        break;
                    }
                    let header = line.to_ascii_lowercase();
                    if let Some(value) = header.strip_prefix("content-length:") {
                        length = value.trim().parse().unwrap();
                    }
                    request.push_str(&line);
                }
                let mut content = vec![0; length];
                reader.read_exact(&mut content).unwrap();
                request.push_str(&String::from_utf8_lossy(&content));
                sender.send(request).unwrap();

                let response = format!(
                    "HTTP/1.1 {} Mock\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    status,
                    body.len(),
                    body
                );
                reader.get_mut().write_all(response.as_bytes()).unwrap();
            }
        });

        (LlmService::new(config), requests)
    }

    #[tokio::test]
    async fn test_speech_retries_as_wav() {
        let (service, requests) = mock_server(vec![
            (400, "response_format='mp3' is not supported"),
            (200, "audio"),
        ]);
        let audio = service
            .request_speech(json!({"response_format": "mp3"}))
            .await;
        assert_eq!(audio, Ok((b"audio".to_vec(), "wav".to_string())));

        let requests: Vec<String> = requests.try_iter().collect();
        assert_eq!(requests.len(), 2);
        assert!(requests[0].contains(r#""response_format":"mp3""#));
        assert!(requests[1].contains(r#""response_format":"wav""#));
    }

    #[tokio::test]
    async fn test_speech_retries_only_once() {
        let (service, requests) = mock_server(vec![
            (400, "bad response_format"),
            (400, "response_format still bad"),
            (200, "audio"),
        ]);
        let error = service
            .request_speech(json!({"response_format": "mp3"}))
            .await;
        assert_eq!(
            error,
            Err("TTS Error (status 400): response_format still bad".to_string())
        );
        assert_eq!(requests.try_iter().count(), 2);
    }

    #[tokio::test]
    async fn test_get_gemini_voices_pages() {
        let (service, requests) = mock_server(vec![
            (
                200,
                r#"{"voices": [{"id": "Kore"}], "next_page_token": "a b&"}"#,
            ),
            (
                200,
                r#"{"voices": [{"id": "Kore"}, {"id": "Puck"}], "nextPageToken": ""}"#,
            ),
        ]);
        assert_eq!(
            service.get_gemini_voices().await,
            Ok(vec![gemini("Kore", ""), gemini("Puck", "")])
        );

        let requests: Vec<String> = requests.try_iter().collect();
        assert_eq!(requests.len(), 2);
        assert!(requests[0].starts_with("GET /gemini/v1beta/voices?page_size=1000 "));
        assert!(
            requests[1].starts_with("GET /gemini/v1beta/voices?page_size=1000&page_token=a+b%26 ")
        );
        for request in requests {
            assert!(request.contains("x-goog-api-key: test-key"));
        }
    }

    #[tokio::test]
    async fn test_get_gemini_voices_error() {
        let (service, _requests) = mock_server(vec![(404, "")]);
        assert_eq!(
            service.get_gemini_voices().await,
            Err("Failed to fetch Gemini voices (404 Not Found)".to_string())
        );

        let (service, _requests) = mock_server(vec![(200, r#"{"items": [{"id": "Kore"}]}"#)]);
        assert!(service.get_gemini_voices().await.is_err());
    }
}

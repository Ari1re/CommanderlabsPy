//! The AI layer: configuration, talking to models, and the AI features
//! that use them.
//!
//! How it fits: [`AiConfig`] (data/ai_config.json) says which provider is
//! used: the built-in engine (`local_llm.rs`, llama.cpp compiled in), a
//! llama.cpp server, Ollama, or an online OpenAI-compatible API.
//! [`LocalAi::connect`] picks the model and `chat` / `chat_streaming` /
//! `chat_json` send requests. On top of that:
//! - `build_ai_commander_profile`: the agent's research summary.
//! - [`generation_hints`]: themes, key cards and cards to avoid for "Let the
//!   AI model help" on the Build screen.
//! - [`test_connection`] / [`list_api_models`]: Settings → AI model.
//!
//! Things to work on:
//! - ~1,600 lines mixing config, transport for four providers and features.
//!   Split into `ai/config.rs`, `ai/client.rs` (one trait, four impls) and
//!   the features.
//! - Only the built-in engine streams answers; Ollama and OpenAI-style APIs
//!   can stream too (`stream: true`).
//! - Small on-device models invent card names. Every feature that takes card
//!   names from a model must check them against the card database (generation
//!   hints do; the agent's profile should be audited).
//! - Online model presets in Settings hard-code model names that will go out
//!   of date; "List models" is the fallback.

use crate::{
    data::{CardDb},
    deck::ParsedDeck,
    deep_agent::OptimizationGoal,
    deep_learn::DeepLearnReport,
    logging,
    sources::DeckSource,
    web_research::{research_commander_web, WebResearchBundle},
};
use anyhow::{anyhow, Context, Result};
use reqwest::blocking::Client;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::HashSet,
    fs,
    path::Path,
    time::Duration,
};

const CONFIG_PATH: &str = "./data/ai_config.json";
const LLAMA_BASE_URL: &str = "http://127.0.0.1:8080";
const OLLAMA_BASE_URL: &str = "http://127.0.0.1:11434";
const LLAMA_MODEL: &str = "Qwen/Qwen2.5-1.5B-Instruct-GGUF:Q4_K_M";
const OLLAMA_MODEL: &str = "qwen2.5:7b-instruct";

/// Where AI requests go: llama.cpp (the built-in engine at the default
/// address, or a llama.cpp server), Ollama, or an online OpenAI-style API.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AiProvider {
    LlamaCpp,
    Ollama,
    Api,
}

impl Default for AiProvider {
    /// The built-in llama.cpp engine is the default provider.
    fn default() -> Self {
        Self::LlamaCpp
    }
}

impl AiProvider {
    /// Provider name for logs and status lines.
    pub fn label(self) -> &'static str {
        match self {
            Self::LlamaCpp => "LLAMA.CPP",
            Self::Ollama => "OLLAMA",
            Self::Api => "API",
        }
    }

    /// Cycle providers (left over from the old terminal UI's provider key).
    pub fn next(self) -> Self {
        match self {
            Self::LlamaCpp => Self::Ollama,
            Self::Ollama => Self::Api,
            Self::Api => Self::LlamaCpp,
        }
    }
}

/// A model choice offered in Settings: name, model id, short description.
#[derive(Debug, Clone, Copy)]
pub struct AiModelPreset {
    pub name: &'static str,
    pub model: &'static str,
    pub description: &'static str,
}

/// The built-in engine's downloadable models (see [`crate::local_llm::PRESETS`]).
const LLAMA_MODELS: [AiModelPreset; 3] = [
    AiModelPreset {
        name: "PHONE",
        model: "Qwen/Qwen2.5-1.5B-Instruct-GGUF:Q4_K_M",
        description: "1.5B • recommended • runs on most phones",
    },
    AiModelPreset {
        name: "LIGHT",
        model: "Qwen/Qwen2.5-0.5B-Instruct-GGUF:Q4_K_M",
        description: "0.5B • smallest and fastest • older phones",
    },
    AiModelPreset {
        name: "BALANCED",
        model: "Qwen/Qwen2.5-3B-Instruct-GGUF:Q4_K_M",
        description: "3B • better answers • computers and newer phones",
    },
];

const OLLAMA_MODELS: [AiModelPreset; 4] = [
    AiModelPreset {
        name: "FAST",
        model: "qwen2.5:3b",
        description: "3B • fastest • lower memory",
    },
    AiModelPreset {
        name: "BALANCED",
        model: "qwen2.5:7b-instruct",
        description: "7B • recommended default",
    },
    AiModelPreset {
        name: "QUALITY",
        model: "qwen2.5:14b-instruct",
        description: "14B • stronger reasoning • more VRAM/RAM",
    },
    AiModelPreset {
        name: "MAX",
        model: "qwen2.5:32b-instruct",
        description: "32B • strongest local preset • heavy",
    },
];

/// The model choices for a provider (none for online APIs: the player
/// types or lists the model).
pub fn model_presets(provider: AiProvider) -> &'static [AiModelPreset] {
    match provider {
        AiProvider::LlamaCpp => &LLAMA_MODELS,
        AiProvider::Ollama => &OLLAMA_MODELS,
        AiProvider::Api => &[],
    }
}

/// `data/ai_config.json`: provider, address and model in use, temperature,
/// timeout, web research on/off, and the online API's key, address and
/// model (kept separately so switching providers doesn't lose them).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AiConfig {
    #[serde(default = "default_enabled")]
    pub enabled: bool,
    #[serde(default)]
    pub provider: AiProvider,
    #[serde(default = "default_base_url")]
    pub base_url: String,
    #[serde(default = "default_model")]
    pub model: String,
    #[serde(default = "default_temperature")]
    pub temperature: f64,
    #[serde(default = "default_timeout")]
    pub timeout_seconds: u64,
    #[serde(default = "default_web_research")]
    pub web_research: bool,
    #[serde(default)]
    pub api_key: String,
    #[serde(default = "default_api_base_url")]
    pub api_base_url: String,
    #[serde(default = "default_api_model")]
    pub api_model: String,
}

/// Serde defaults, so older config files missing a field still load.
fn default_enabled() -> bool { true }
fn default_base_url() -> String { LLAMA_BASE_URL.to_string() }
fn default_model() -> String { LLAMA_MODEL.to_string() }
fn default_temperature() -> f64 { 0.15 }
fn default_timeout() -> u64 { 180 }
fn default_web_research() -> bool { true }
fn default_api_base_url() -> String {
    "https://api.openai.com".to_string()
}
fn default_api_model() -> String {
    "gpt-4.1-mini".to_string()
}

impl Default for AiConfig {
    /// Fresh config: built-in engine with the Phone model, web research on.
    fn default() -> Self {
        Self {
            enabled: true,
            provider: AiProvider::LlamaCpp,
            base_url: LLAMA_BASE_URL.to_string(),
            model: LLAMA_MODEL.to_string(),
            temperature: default_temperature(),
            timeout_seconds: default_timeout(),
            web_research: true,
            api_key: String::new(),
            api_base_url: default_api_base_url(),
            api_model: default_api_model(),
        }
    }
}

impl AiConfig {
    /// Read the config, migrating pre-provider configs (Ollama only) to the
    /// llama.cpp default; create it on first run.
    pub fn load_or_create() -> Self {
        if let Ok(text) = fs::read_to_string(CONFIG_PATH) {
            if let Ok(value) = serde_json::from_str::<Value>(&text) {
                if value.get("provider").is_some() {
                    if let Ok(config) = serde_json::from_value::<Self>(value) {
                        return config;
                    }
                } else if let Ok(old) = serde_json::from_value::<Self>(value) {
                    // Pre-provider configs were Ollama-only. Migrate them to
                    // the new llama.cpp default rather than silently starting
                    // or downloading Ollama.
                    let mut config = old;
                    config.provider = AiProvider::LlamaCpp;
                    config.base_url = LLAMA_BASE_URL.to_string();
                    config.model = LLAMA_MODEL.to_string();
                    let _ = config.save();
                    return config;
                }
            }
        }

        let config = Self::default();
        let _ = config.save();
        config
    }

    /// Write the config file.
    pub fn save(&self) -> Result<()> {
        if let Some(parent) = Path::new(CONFIG_PATH).parent() {
            fs::create_dir_all(parent)
                .context("Could not create AI config directory")?;
        }

        fs::write(
            CONFIG_PATH,
            serde_json::to_string_pretty(self)?,
        )
        .context("Could not save AI configuration")?;

        Ok(())
    }

    /// Switch provider and point at its default address and model (for online
    /// APIs: the saved API address and model).
    pub fn set_provider(&mut self, provider: AiProvider) {
        self.provider = provider;

        match provider {
            AiProvider::LlamaCpp => {
                self.base_url = LLAMA_BASE_URL.to_string();
                self.model = LLAMA_MODEL.to_string();
            }
            AiProvider::Ollama => {
                self.base_url = OLLAMA_BASE_URL.to_string();
                self.model = OLLAMA_MODEL.to_string();
            }
            AiProvider::Api => {
                self.base_url = self.api_base_url.clone();
                self.model = self.api_model.clone();
            }
        }
    }

    /// True when requests go to the engine compiled into the app rather
    /// than a llama.cpp server: the llama.cpp provider at its default local
    /// address, in a build that includes the engine.
    pub fn uses_built_in(&self) -> bool {
        self.provider == AiProvider::LlamaCpp
            && crate::llama::is_local_llama_url(&self.base_url)
            && crate::local_llm::available()
    }

    /// Switch to the next provider (old terminal UI).
    pub fn cycle_provider(&mut self) {
        self.set_provider(self.provider.next());
    }

    /// Pick a preset model by position; false if there's no such preset.
    pub fn set_model_preset(&mut self, index: usize) -> bool {
        let Some(preset) = model_presets(self.provider).get(index) else {
            return false;
        };

        self.model = preset.model.to_string();
        true
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AiWinPackage {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub cards: Vec<String>,
    #[serde(default)]
    pub role: String,
    #[serde(default)]
    pub priority: u8,
    #[serde(default)]
    pub notes: String,
}

/// The agent's AI research summary for a commander: archetypes, game plan,
/// win packages, priority/avoid cards, mulligan and interaction advice,
/// community findings, notes, sources. `enabled` is false (with
/// `fallback_reason`) when no model answered, and the agent carries on
/// with its own analysis.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AiCommanderProfile {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub commander_summary: String,
    #[serde(default)]
    pub primary_archetypes: Vec<String>,
    #[serde(default)]
    pub recommended_archetype: String,
    #[serde(default)]
    pub gameplan: Vec<String>,
    #[serde(default)]
    pub win_packages: Vec<AiWinPackage>,
    #[serde(default)]
    pub priority_cards: Vec<String>,
    #[serde(default)]
    pub avoid_or_question_cards: Vec<String>,
    #[serde(default)]
    pub mulligan_priorities: Vec<String>,
    #[serde(default)]
    pub interaction_priorities: Vec<String>,
    #[serde(default)]
    pub mana_notes: Vec<String>,
    #[serde(default)]
    pub community_findings: Vec<String>,
    #[serde(default)]
    pub rules_notes: Vec<String>,
    #[serde(default)]
    pub evidence_notes: Vec<String>,
    #[serde(default)]
    pub testing_requests: Vec<String>,
    #[serde(default)]
    pub feedback_preferences: Vec<String>,
    #[serde(default)]
    pub source_count: usize,
    #[serde(default)]
    pub sources: Vec<DeckSource>,
    #[serde(default)]
    pub fallback_reason: String,
}

impl AiCommanderProfile {
    /// An empty profile saying why the AI wasn't used.
    pub fn fallback(reason: impl Into<String>) -> Self {
        Self {
            enabled: false,
            fallback_reason: reason.into(),
            ..Self::default()
        }
    }
}

/// A connected AI: the config, an HTTP client and the model actually used.
pub struct LocalAi {
    config: AiConfig,
    client: Client,
    model: String,
    /// Online APIs: the model switched to after the configured one came back
    /// "not found" (retired by the service), for the rest of this session.
    replacement_model: std::sync::Mutex<Option<String>>,
}

enum ApiReply {
    Text(String),
    Failed(reqwest::StatusCode, String),
}

/// An HTTP error from an online AI with the service's own message (Google,
/// OpenAI and others explain the problem in the body: bad key, no quota…).
fn api_error(status: reqwest::StatusCode, body: &str, model: &str) -> anyhow::Error {
    let detail = serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|v| {
            let v = if v.is_array() { v.get(0).cloned()? } else { v };
            v.get("error")
                .and_then(|e| e.get("message").or(Some(e)))
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .unwrap_or_else(|| body.chars().take(300).collect());
    let detail = detail.trim();
    if detail.is_empty() {
        anyhow!("AI API returned HTTP {status} for model {model}")
    } else {
        anyhow!("AI API returned HTTP {status} for model {model}: {detail}")
    }
}

/// A replacement model named in an error message: Google answers a retired
/// model with "…Please update your code to use models/gemini-3.8-flash…".
fn suggested_model(body: &str) -> Option<String> {
    let lower = body.to_ascii_lowercase();
    let at = lower.find("to use ")? + "to use ".len();
    let name: String = body[at..]
        .trim_start_matches('`')
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_' | '/' | ':'))
        .collect();
    let name = name.trim_end_matches(['.', ':']).trim_start_matches("models/").to_string();
    (name.len() > 2 && name.chars().any(|c| c.is_ascii_digit())).then_some(name)
}

/// Version numbers in a model name: "gemini-3.8-flash" → [3, 8].
fn model_version(name: &str) -> Vec<u32> {
    name.split(|c: char| !c.is_ascii_digit()).filter_map(|n| n.parse().ok()).collect()
}

/// The word parts of a model name: "gemini-2.5-flash-lite" → {gemini, flash, lite}.
fn model_words(name: &str) -> std::collections::BTreeSet<String> {
    name.to_ascii_lowercase()
        .split(|c: char| !c.is_ascii_alphabetic())
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect()
}

/// The newest model of the same kind as a retired one, from a service's
/// model list: same name words (gemini + flash, not flash-lite or image),
/// a stable release over previews, then the highest version. None when
/// nothing of that kind is listed.
fn replacement_model(retired: &str, available: &[String]) -> Option<String> {
    const NOT_CHAT: &[&str] = &[
        "embedding", "embed", "tts", "image", "live", "audio", "transcribe", "veo", "imagen", "aqa", "omni", "robotics", "computer",
    ];
    const UNSTABLE: &[&str] = &["preview", "exp", "experimental", "latest"];
    let retired = retired.trim().trim_start_matches("models/");
    let wanted: std::collections::BTreeSet<String> =
        model_words(retired).into_iter().filter(|w| !UNSTABLE.contains(&w.as_str())).collect();
    if wanted.is_empty() {
        return None;
    }
    let retired_key = retired.to_ascii_lowercase();
    available
        .iter()
        .map(|name| name.trim().trim_start_matches("models/").to_string())
        .filter(|name| name.to_ascii_lowercase() != retired_key)
        .filter_map(|name| {
            let words = model_words(&name);
            if words.iter().any(|w| NOT_CHAT.contains(&w.as_str())) {
                return None;
            }
            let core: std::collections::BTreeSet<String> =
                words.iter().filter(|w| !UNSTABLE.contains(&w.as_str())).cloned().collect();
            if core != wanted {
                return None;
            }
            let stable = !words.iter().any(|w| UNSTABLE.contains(&w.as_str()));
            // Dated snapshots ("-001", "-09-2025") rank below the plain name.
            let plain = !name.chars().rev().take(3).all(|c| c.is_ascii_digit());
            Some(((stable, model_version(&name), plain), name))
        })
        .max_by(|a, b| a.0.cmp(&b.0))
        .map(|(_, name)| name)
}

/// The chat completions URL for an OpenAI-compatible service, whether its
/// base address ends in /v1, /openai or nothing.
fn openai_chat_url(base_url: &str) -> String {
    let base = base_url.trim().trim_end_matches('/');

    // Most services put their OpenAI-compatible API under /v1; Gemini's is
    // under /v1beta/openai.
    if base.ends_with("/v1") || base.ends_with("/openai") {
        format!("{base}/chat/completions")
    } else {
        format!("{base}/v1/chat/completions")
    }
}

#[cfg(test)]
mod model_tests {
    use super::replacement_model;

    fn list(names: &[&str]) -> Vec<String> {
        names.iter().map(|n| n.to_string()).collect()
    }

    #[test]
    fn retired_gemini_flash_moves_to_newest_stable_flash() {
        let names = list(&[
            "models/gemini-2.5-flash",
            "models/gemini-2.5-flash-lite",
            "models/gemini-3.5-flash",
            "models/gemini-3.5-flash-lite",
            "models/gemini-3.8-flash",
            "models/gemini-3.9-flash-preview",
            "models/gemini-3.1-flash-image",
            "models/gemini-3.8-flash-tts",
            "models/gemini-embedding-2",
            "models/gemini-3.1-pro",
        ]);
        assert_eq!(replacement_model("gemini-2.5-flash", &names).as_deref(), Some("gemini-3.8-flash"));
        assert_eq!(replacement_model("gemini-2.5-flash-lite", &names).as_deref(), Some("gemini-3.5-flash-lite"));
        assert_eq!(replacement_model("gemini-2.5-pro", &names).as_deref(), Some("gemini-3.1-pro"));
        assert_eq!(replacement_model("mistral-small", &names), None);
    }

    #[test]
    fn saved_names_with_the_models_prefix_still_match() {
        let names = list(&["models/gemini-2.5-flash", "models/gemini-3.8-flash", "models/gemini-3.5-flash-lite"]);
        assert_eq!(replacement_model("models/gemini-2.5-flash", &names).as_deref(), Some("gemini-3.8-flash"));
    }

    #[test]
    fn replacement_named_in_googles_error() {
        let body = r#"[{"error":{"code":404,"message":"This model models/gemini-2.5-flash is no longer available to new users. Please update your code to use models/gemini-3.8-flash for the latest features and improvements.","status":"NOT_FOUND"}}]"#;
        assert_eq!(super::suggested_model(body).as_deref(), Some("gemini-3.8-flash"));
        assert_eq!(super::suggested_model("model not found"), None);
    }

    #[test]
    fn previews_only_when_nothing_stable() {
        let names = list(&["gemini-3.9-flash-preview"]);
        assert_eq!(replacement_model("gemini-2.5-flash", &names).as_deref(), Some("gemini-3.9-flash-preview"));
    }
}

#[cfg(test)]
mod url_tests {
    use super::openai_chat_url;

    #[test]
    fn chat_urls_for_common_services() {
        assert_eq!(openai_chat_url("https://api.openai.com"), "https://api.openai.com/v1/chat/completions");
        assert_eq!(openai_chat_url("https://api.anthropic.com/v1/"), "https://api.anthropic.com/v1/chat/completions");
        assert_eq!(
            openai_chat_url("https://generativelanguage.googleapis.com/v1beta/openai"),
            "https://generativelanguage.googleapis.com/v1beta/openai/chat/completions"
        );
        assert_eq!(openai_chat_url("https://api.groq.com/openai/v1"), "https://api.groq.com/openai/v1/chat/completions");
    }
}

/// Get JSON out of a model's answer even when it isn't clean: plain JSON,
/// JSON in a ```json fence, or the first {...}/[...] inside other text.
fn parse_local_ai_json(content: &str) -> Result<Value> {
    let trimmed = content.trim();

    if let Ok(value) = serde_json::from_str::<Value>(trimmed) {
        return Ok(value);
    }

    let unfenced = strip_markdown_json_fence(trimmed);

    if let Ok(value) = serde_json::from_str::<Value>(unfenced) {
        return Ok(value);
    }

    if let Some(candidate) = extract_first_json_value(unfenced) {
        if let Ok(value) = serde_json::from_str::<Value>(candidate) {
            return Ok(value);
        }
    }

    Err(anyhow!(
        "Local AI did not return parseable JSON. Response began: {}",
        trimmed.chars().take(320).collect::<String>(),
    ))
}

/// Remove a ``` code fence around an answer.
fn strip_markdown_json_fence(content: &str) -> &str {
    let trimmed = content.trim();

    if !trimmed.starts_with("```") {
        return trimmed;
    }

    let Some(first_newline) = trimmed.find('\n') else {
        return trimmed;
    };

    let body = &trimmed[first_newline + 1..];

    if let Some(end) = body.rfind("```") {
        return body[..end].trim();
    }

    body.trim()
}

/// The first balanced {...} or [...] in a text (string-aware).
fn extract_first_json_value(content: &str) -> Option<&str> {
    let bytes = content.as_bytes();

    for (start, byte) in bytes.iter().enumerate() {
        let (open, close) = match byte {
            b'{' => (b'{', b'}'),
            b'[' => (b'[', b']'),
            _ => continue,
        };

        let mut depth = 0usize;
        let mut in_string = false;
        let mut escaped = false;

        for index in start..bytes.len() {
            let current = bytes[index];

            if in_string {
                if escaped {
                    escaped = false;
                    continue;
                }

                match current {
                    b'\\' => escaped = true,
                    b'"' => in_string = false,
                    _ => {}
                }

                continue;
            }

            if current == b'"' {
                in_string = true;
                continue;
            }

            if current == open {
                depth += 1;
                continue;
            }

            if current == close {
                depth = depth.saturating_sub(1);

                if depth == 0 {
                    return content.get(start..=index);
                }
            }
        }
    }

    None
}

impl LocalAi {
    /// Get ready to send requests with the configured provider: for the
    /// built-in engine, find a downloaded model; for servers, ask which models
    /// they have (picking the configured one, else the first); for online APIs,
    /// just use the configured model. Fails with a message the UI can show.
    pub fn connect() -> Result<Self> {
        let config = AiConfig::load_or_create();

        if !config.enabled {
            return Err(anyhow!("Local AI is disabled in {CONFIG_PATH}."));
        }

        let client = Client::builder()
            .timeout(Duration::from_secs(config.timeout_seconds.max(15)))
            .build()
            .context("Could not initialize local AI HTTP client")?;

        let available = match config.provider {
            AiProvider::LlamaCpp if config.uses_built_in() => {
                let preset = crate::local_llm::resolve_installed(&config.model).ok_or_else(|| {
                    anyhow!("No AI model is downloaded yet. Download one in Settings → AI model.")
                })?;
                vec![preset.id.to_string()]
            }

            AiProvider::LlamaCpp => {
                let url = format!(
                    "{}/v1/models",
                    config.base_url.trim_end_matches('/'),
                );

                let value = client
                    .get(&url)
                    .send()
                    .context(
                        "Could not connect to llama.cpp. Check the startup status and local AI logs.",
                    )?
                    .error_for_status()
                    .context("llama.cpp rejected the model-list request")?
                    .json::<Value>()
                    .context("Could not parse llama.cpp model list")?;

                value
                    .get("data")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(|entry| {
                        entry
                            .get("id")
                            .and_then(Value::as_str)
                            .map(str::to_string)
                    })
                    .collect::<Vec<_>>()
            }

            AiProvider::Ollama => {
                let url = format!(
                    "{}/api/tags",
                    config.base_url.trim_end_matches('/'),
                );

                let value = client
                    .get(&url)
                    .send()
                    .context(
                        "Could not connect to Ollama. Ollama is only started when explicitly selected in Settings.",
                    )?
                    .error_for_status()
                    .context("Ollama rejected the model-list request")?
                    .json::<Value>()
                    .context("Could not parse Ollama model list")?;

                value
                    .get("models")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(|entry| {
                        entry
                            .get("name")
                            .and_then(Value::as_str)
                            .map(str::to_string)
                    })
                    .collect::<Vec<_>>()
            }

            AiProvider::Api => {
                vec![config.model.clone()]
            }
        };

        let model = available
            .iter()
            .find(|name| {
                name.eq_ignore_ascii_case(config.model.trim())
            })
            .cloned()
            .or_else(|| available.first().cloned())
            .unwrap_or_else(|| config.model.clone());

        logging::record(
            "AI",
            format!(
                "CONNECTED • provider={} • model={} • base_url={}",
                config.provider.label(),
                model,
                config.base_url,
            ),
        );

        Ok(Self {
            config,
            client,
            model,
            replacement_model: std::sync::Mutex::new(None),
        })
    }

    /// The model in use.
    pub fn model(&self) -> &str {
        &self.model
    }

    /// The model actually answering: the configured one, or what it was
    /// switched to after the service retired it.
    pub fn active_model(&self) -> String {
        self.replacement_model.lock().ok().and_then(|m| m.clone()).unwrap_or_else(|| self.model.clone())
    }

    /// One chat request to an OpenAI-compatible online API. When the service
    /// answers 404 (the model was retired or renamed, as Google did with
    /// gemini-2.5-flash), list the service's models, switch to the newest
    /// one of the same kind, retry once and save it to the AI settings.
    ///
    /// `quick` asks for little "thinking" (chat answers; Google Gemini
    /// otherwise thinks at length before replying). `on_text` streams the
    /// answer so far, so the chat shows it as it's written.
    fn api_chat(&self, api_messages: &[Value], quick: bool, on_text: Option<&dyn Fn(&str)>) -> Result<String> {
        let current = self
            .replacement_model
            .lock()
            .ok()
            .and_then(|m| m.clone())
            .unwrap_or_else(|| self.model.clone());

        match self.api_chat_with(&current, api_messages, quick, on_text)? {
            ApiReply::Text(text) => Ok(text),
            ApiReply::Failed(status, body) if status.as_u16() == 404 => {
                // The service's own suggestion first ("…update your code to
                // use models/gemini-3.8-flash"), then its model list.
                let suggested = suggested_model(&body);
                let names = list_api_models(&self.config.base_url, &self.config.api_key).unwrap_or_default();
                let listed = replacement_model(&current, &names);
                if suggested.is_none() && names.is_empty() {
                    logging::record("AI", "MODEL RETIRED • could not list the service's models");
                }
                let Some(next) = suggested.or(listed) else {
                    return Err(api_error(status, &body, &current)).context(
                        "The AI service doesn't have this model any more. Pick another in Settings → AI model (List models shows what your key can use).",
                    );
                };
                logging::record("AI", format!("MODEL RETIRED • {current} → {next} • retrying"));
                match self.api_chat_with(&next, api_messages, quick, on_text)? {
                    ApiReply::Text(text) => {
                        if let Ok(mut slot) = self.replacement_model.lock() {
                            *slot = Some(next.clone());
                        }
                        let mut config = AiConfig::load_or_create();
                        if config.provider == AiProvider::Api && config.model.eq_ignore_ascii_case(&current) {
                            config.model = next.clone();
                            config.api_model = next.clone();
                            let _ = config.save();
                        }
                        Ok(text)
                    }
                    ApiReply::Failed(status, body) => Err(api_error(status, &body, &next)),
                }
            }
            ApiReply::Failed(status, body) => Err(api_error(status, &body, &current)),
        }
    }

    fn api_chat_with(
        &self,
        model: &str,
        api_messages: &[Value],
        quick: bool,
        on_text: Option<&dyn Fn(&str)>,
    ) -> Result<ApiReply> {
        // Only Google takes this here: OpenAI's non-reasoning models reject it.
        let low_thinking = quick && self.config.base_url.contains("generativelanguage.googleapis.com");
        let reply = self.api_request(model, api_messages, low_thinking, on_text)?;
        // A model that won't take a thinking setting: ask again without it.
        if let ApiReply::Failed(status, body) = &reply {
            if low_thinking && status.as_u16() == 400 && body.to_ascii_lowercase().contains("reasoning") {
                logging::record("AI", format!("THINKING SETTING REFUSED • {model} • retrying without it"));
                return self.api_request(model, api_messages, false, on_text);
            }
        }
        Ok(reply)
    }

    /// One chat request, asked again (up to twice) when the service sends
    /// an answer with no text: Gemini and some other hosted models do that
    /// now and then, and the next try usually works.
    fn api_request(
        &self,
        model: &str,
        api_messages: &[Value],
        low_thinking: bool,
        on_text: Option<&dyn Fn(&str)>,
    ) -> Result<ApiReply> {
        let mut last = None;
        for attempt in 0..3 {
            match self.api_request_once(model, api_messages, low_thinking, on_text) {
                Err(err) if err.downcast_ref::<EmptyAnswer>().is_some() => {
                    logging::record("AI", format!("EMPTY ANSWER • {model} • try {} • {err}", attempt + 1));
                    last = Some(err);
                    std::thread::sleep(std::time::Duration::from_millis(1500 * (attempt + 1) as u64));
                }
                other => return other,
            }
        }
        Err(last.unwrap_or_else(|| anyhow!("The AI model sent an empty answer")).context("after 3 tries"))
    }

    fn api_request_once(
        &self,
        model: &str,
        api_messages: &[Value],
        low_thinking: bool,
        on_text: Option<&dyn Fn(&str)>,
    ) -> Result<ApiReply> {
        let url = openai_chat_url(&self.config.base_url);
        let mut request = json!({
            "model": model,
            "temperature": self.config.temperature,
            "messages": api_messages,
        });
        if low_thinking {
            request["reasoning_effort"] = json!("low");
        }
        if on_text.is_some() {
            request["stream"] = json!(true);
        }
        let mut builder = self.client.post(&url).json(&request);
        if !self.config.api_key.trim().is_empty() {
            builder = builder.bearer_auth(self.config.api_key.trim());
        }
        // Phones drop off the network for a moment (a DNS lookup fails while
        // switching between Wi-Fi and mobile data), and hosted APIs answer
        // "busy" or "slow down" now and then. Neither should stop a build:
        // try again a couple of times before giving up.
        const WAITS: [u64; 2] = [1500, 4000];
        let mut attempt = 0;
        let response = loop {
            let this = builder.try_clone().ok_or_else(|| anyhow!("AI API request could not be repeated"))?;
            match this.send() {
                Ok(resp) => {
                    let code = resp.status().as_u16();
                    if matches!(code, 429 | 502 | 503 | 504) && attempt < WAITS.len() {
                        // Honour the server's Retry-After, up to 20 s.
                        let wait = resp
                            .headers()
                            .get(reqwest::header::RETRY_AFTER)
                            .and_then(|v| v.to_str().ok())
                            .and_then(|v| v.trim().parse::<u64>().ok())
                            .map(|secs| (secs * 1000).min(20_000))
                            .unwrap_or(WAITS[attempt]);
                        logging::record("AI", format!("API BUSY • {model} • HTTP {code} • retrying in {wait} ms"));
                        std::thread::sleep(std::time::Duration::from_millis(wait));
                        attempt += 1;
                        continue;
                    }
                    break resp;
                }
                Err(err) if (err.is_connect() || err.is_request()) && !err.is_timeout() && attempt < WAITS.len() => {
                    logging::record("AI", format!("API UNREACHABLE • {model} • {err} • retrying in {} ms", WAITS[attempt]));
                    std::thread::sleep(std::time::Duration::from_millis(WAITS[attempt]));
                    attempt += 1;
                }
                Err(err) => {
                    let hint = if err.is_connect() {
                        " (after 3 tries; check this device's internet connection)"
                    } else {
                        ""
                    };
                    return Err(anyhow::Error::new(err).context(format!("AI API request failed{hint}")));
                }
            }
        };
        let status = response.status();
        if !status.is_success() {
            let body = response.text().unwrap_or_default();
            return Ok(ApiReply::Failed(status, body));
        }
        let streamed = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|t| t.contains("event-stream"));
        if let (true, Some(on_text)) = (streamed, on_text) {
            // Server-sent events: "data: {chunk}" lines, then "data: [DONE]".
            use std::io::BufRead;
            let mut text = String::new();
            for line in std::io::BufReader::new(response).lines() {
                let line = line.context("The AI API stream broke off")?;
                let Some(data) = line.strip_prefix("data:").map(str::trim) else { continue };
                if data == "[DONE]" {
                    break;
                }
                let Ok(chunk) = serde_json::from_str::<Value>(data) else { continue };
                if let Some(err) = chunk.get("error") {
                    return Ok(ApiReply::Failed(reqwest::StatusCode::BAD_GATEWAY, json!({ "error": err }).to_string()));
                }
                if let Some(piece) = chunk
                    .pointer("/choices/0/delta/content")
                    .and_then(Value::as_str)
                    .filter(|p| !p.is_empty())
                {
                    text.push_str(piece);
                    on_text(&text);
                }
            }
            if text.trim().is_empty() {
                return Err(EmptyAnswer(String::new()).into());
            }
            return Ok(ApiReply::Text(text));
        }
        let response = response.json::<Value>().context("Could not parse AI API response")?;
        if let Some(err) = response.get("error") {
            return Ok(ApiReply::Failed(reqwest::StatusCode::BAD_GATEWAY, json!({ "error": err }).to_string()));
        }
        let message = response.pointer("/choices/0/message");
        // Plain text, or (some services) a list of text parts.
        let text = match message.and_then(|m| m.get("content")) {
            Some(Value::String(t)) => t.clone(),
            Some(Value::Array(parts)) => parts
                .iter()
                .filter_map(|p| p.get("text").and_then(Value::as_str).or_else(|| p.as_str()))
                .collect::<Vec<_>>()
                .join(""),
            _ => String::new(),
        };
        if text.trim().is_empty() {
            let reason = response
                .pointer("/choices/0/finish_reason")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            return Err(EmptyAnswer(reason).into());
        }
        Ok(ApiReply::Text(text))
    }

    /// The provider in use.
    pub fn provider(&self) -> AiProvider {
        self.config.provider
    }

    /// A plain chat completion: system prompt plus (role, content) turns.
    pub fn chat(&self, system: &str, turns: &[(String, String)]) -> Result<String> {
        self.chat_messages(system, turns, false)
    }

    /// [`Self::chat`], calling `on_text` with the answer so far as it's
    /// written. Only the built-in engine streams; other providers report
    /// the whole answer once it arrives.
    pub fn chat_streaming(&self, system: &str, turns: &[(String, String)], on_text: &dyn Fn(&str)) -> Result<String> {
        let answer = self.chat_messages_with(system, turns, false, Some(on_text))?;
        on_text(&answer);
        Ok(answer)
    }

    /// `chat_messages_with` without streaming.
    fn chat_messages(
        &self,
        system: &str,
        turns: &[(String, String)],
        json_mode: bool,
    ) -> Result<String> {
        self.chat_messages_with(system, turns, json_mode, None)
    }

    /// Send one chat to the configured provider and return the answer text.
    /// Built-in engine: in-process (streams through `on_text`, JSON mode uses
    /// a grammar). llama.cpp server: OpenAI-style request (JSON mode via
    /// `response_format`). Online API: OpenAI-style with the key (no JSON mode,
    /// some services reject it). Ollama: its own /api/chat format.
    fn chat_messages_with(
        &self,
        system: &str,
        turns: &[(String, String)],
        json_mode: bool,
        on_text: Option<&dyn Fn(&str)>,
    ) -> Result<String> {
        let mut api_messages = vec![json!({
            "role": "system",
            "content": system,
        })];

        for (role, content) in turns {
            let normalized_role = match role.as_str() {
                "assistant" => "assistant",
                "system" => "user",
                _ => "user",
            };

            api_messages.push(json!({
                "role": normalized_role,
                "content": content,
            }));
        }

        match self.config.provider {
            AiProvider::LlamaCpp if self.config.uses_built_in() => {
                let model = crate::local_llm::preset(&self.model)
                    .ok_or_else(|| anyhow!("Unknown built-in AI model {}", self.model))?;
                crate::local_llm::chat(&crate::local_llm::ChatRequest {
                    model,
                    system,
                    turns,
                    temperature: self.config.temperature as f32,
                    json: json_mode,
                    on_text,
                })
            }

            AiProvider::LlamaCpp => {
                let url = openai_chat_url(&self.config.base_url);

                let mut request = json!({
                    "model": self.model,
                    "temperature": self.config.temperature,
                    "messages": api_messages,
                });

                if json_mode {
                    request["response_format"] = json!({
                        "type": "json_object"
                    });
                }

                let response = self
                    .client
                    .post(&url)
                    .json(&request)
                    .send()
                    .context("llama.cpp AI request failed")?
                    .error_for_status()
                    .context("llama.cpp returned an HTTP error")?
                    .json::<Value>()
                    .context("Could not parse llama.cpp response envelope")?;

                response
                    .get("choices")
                    .and_then(Value::as_array)
                    .and_then(|choices| choices.first())
                    .and_then(|choice| choice.get("message"))
                    .and_then(|message| message.get("content"))
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .ok_or_else(|| {
                        anyhow!(
                            "llama.cpp response did not include choices[0].message.content"
                        )
                    })
            }

            AiProvider::Api => {
                // Keep the API path broadly OpenAI-compatible. Some
                // providers reject response_format even though they support
                // chat completions; the grounded prompt plus robust JSON
                // extraction handles structured responses instead.
                // Chat answers think briefly and stream; JSON tasks (the
                // deck draft, hints) keep the model's full thinking.
                self.api_chat(&api_messages, !json_mode, on_text)
            }

            AiProvider::Ollama => {
                let url = format!(
                    "{}/api/chat",
                    self.config.base_url.trim_end_matches('/'),
                );

                let mut request = json!({
                    "model": self.model,
                    "stream": false,
                    "options": {
                        "temperature": self.config.temperature,
                        "num_ctx": 16384
                    },
                    "messages": api_messages,
                });

                if json_mode {
                    request["format"] = json!("json");
                }

                let response = self
                    .client
                    .post(&url)
                    .json(&request)
                    .send()
                    .context("Ollama AI request failed")?
                    .error_for_status()
                    .context("Ollama returned an HTTP error")?
                    .json::<Value>()
                    .context("Could not parse Ollama response envelope")?;

                response
                    .get("message")
                    .and_then(|message| message.get("content"))
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .ok_or_else(|| {
                        anyhow!(
                            "Ollama response did not include message.content"
                        )
                    })
            }
        }
    }

    /// One question with a system prompt.
    fn chat_content(
        &self,
        system: &str,
        prompt: &str,
        json_mode: bool,
    ) -> Result<String> {
        self.chat_messages(
            system,
            &[("user".to_string(), prompt.to_string())],
            json_mode,
        )
    }

    /// One question whose answer should be JSON, parsed leniently.
    fn chat_json(
        &self,
        system: &str,
        prompt: &str,
    ) -> Result<Value> {
        let content = self.chat_content(system, prompt, true)?;

        parse_local_ai_json(&content)
    }

    /// A multi-turn chat answered with one JSON object: the deck agent's
    /// conversation (its actions and the app's tool results). Returns the
    /// raw answer too, to put back in the conversation.
    pub fn chat_json_turns(&self, system: &str, turns: &[(String, String)]) -> Result<(Value, String)> {
        let content = self.chat_messages(system, turns, true)?;
        let value = parse_local_ai_json(&content)?;
        Ok((value, content))
    }
}


/// The agent's AI research step: connect to the model, gather web research
/// (if on), build a grounded context (deck, research, references, rules
/// notes), ask for a JSON profile, then clean it (`sanitize_profile`).
/// Any failure returns a fallback profile instead of an error, so the agent
/// always keeps going.
pub fn build_ai_commander_profile<F>(
    deck: &ParsedDeck,
    db: &CardDb,
    bracket: u8,
    goal: OptimizationGoal,
    preferred_archetype: Option<&str>,
    style_brief: Option<&str>,
    user_references: &[DeckSource],
    research: &DeepLearnReport,
    mut progress: F,
) -> AiCommanderProfile
where
    F: FnMut(String),
{
    progress(
        "[AI] Initializing configured MTG reasoning model.".to_string()
    );

    let ai = match LocalAi::connect() {
        Ok(ai) => ai,
        Err(err) => {
            progress(format!(
                "[AI] AI model unavailable • deterministic optimizer remains active • {err}"
            ));

            return AiCommanderProfile::fallback(format!("{err:#}"));
        }
    };

    progress(format!(
        "[AI] Connected to {} model {}.",
        ai.provider().label(),
        ai.model(),
    ));

    let web = if ai.config.web_research {
        progress(
            "[AI] Gathering cached Reddit/community/rules research."
                .to_string(),
        );

        research_commander_web(
            &research.commander_names,
            bracket,
            goal,
            |line| progress(format!("[AI WEB] {line}")),
        )
        .unwrap_or_default()
    } else {
        WebResearchBundle::default()
    };

    progress(format!(
        "[AI] Building grounded context • reference decks={} • EDHREC signals={} • web sources={}.",
        research.reference_decks,
        research.edhrec_signals,
        web.sources.len(),
    ));

    let context = build_grounded_context(
        deck,
        db,
        bracket,
        goal,
        preferred_archetype,
        style_brief,
        user_references,
        research,
        &web,
    );

    let system = r#"You are Commander Lab's local Magic: The Gathering Commander optimization planner.

You do NOT have authority over the program's deterministic rules, legality, bracket, combo, or simulation engines. Those are authoritative. Your job is strategic synthesis: infer coherent commander gameplans, archetypes, card packages, mulligan priorities, interaction needs, and cards worth testing.

Rules:
- When JSON is requested, return raw JSON only. Do not wrap it in Markdown code fences and do not add prose before or after it.
- Never invent a card, Oracle text, combo, source, statistic, or rule.
- Treat supplied Scryfall/Commander Lab card data as authoritative card text.
- Treat supplied Commander Spellbook results as authoritative combo evidence.
- Treat official/Wizards source excerpts as higher priority than community discussion for rules.
- Treat Reddit/community material as strategic opinion only.
- USER-SUPPLIED HIGH-PRIORITY REFERENCES are intentional exemplars. Analyze what makes those decks play the way they do: engines, packages, mana structure, interaction profile, win conditions, sequencing and card overlap. Use them strongly to guide the requested feel, but do not blindly copy cards that conflict with the current commander, bracket, legality, or explicit user goals.
- Keep the requested Commander bracket as a hard constraint.
- Optimize normal decks for the earliest RELIABLE win, not a single lucky hand.
- If the objective is STAX LOCK, optimize for earliest reliable asymmetric lock; winning afterward is secondary.
- Prefer cards/packages that are individually useful, redundant, mana-efficient, and supported by reference evidence.
- Do not recommend off-color or Commander-illegal cards.
- Read the user's build brief as instructions for both deck construction and evaluation.
- Extract how the user wants the deck tested into testing_requests. Only describe tests Commander Lab can actually support from the supplied deterministic simulation data; if the user asks for an unsupported opponent/meta simulation, flag it as requested feedback rather than pretending it was performed.
- Extract how the user wants results explained into feedback_preferences (for example concise summary, explain every cut, emphasize consistency, discuss mulligans, compare packages).
- Do not expose hidden chain-of-thought. Return concise evidence-backed conclusions only.

Return one JSON object with exactly these keys:
commander_summary: string
primary_archetypes: array of strings
recommended_archetype: string
gameplan: array of strings
win_packages: array of objects {name:string,cards:array of strings,role:string,priority:number 0-100,notes:string}
priority_cards: array of card names
avoid_or_question_cards: array of card names
mulligan_priorities: array of strings
interaction_priorities: array of strings
mana_notes: array of strings
community_findings: array of strings
rules_notes: array of strings
evidence_notes: array of strings
testing_requests: array of strings
feedback_preferences: array of strings
"#;

    progress(
        "[AI] Synthesizing commander strategy and min/max search directions."
            .to_string(),
    );

    let value = match ai.chat_json(system, &context) {
        Ok(value) => value,
        Err(err) => {
            progress(format!(
                "[AI] Strategy synthesis failed • deterministic optimizer continues • {err}"
            ));
            return AiCommanderProfile::fallback(format!("{err:#}"));
        }
    };

    let mut profile =
        match serde_json::from_value::<AiCommanderProfile>(value) {
            Ok(profile) => profile,
            Err(err) => {
                progress(format!(
                    "[AI] Could not decode strategy profile • {err}"
                ));
                return AiCommanderProfile::fallback(format!("{err:#}"));
            }
        };

    profile.enabled = true;
    profile.model = ai.active_model();
    profile.sources = web.sources;

    for source in user_references {
        if !profile.sources.iter().any(|existing| {
            existing.url.eq_ignore_ascii_case(&source.url)
                && existing.title.eq_ignore_ascii_case(&source.title)
        }) {
            profile.sources.push(source.clone());
        }
    }

    profile.source_count = profile.sources.len();

    sanitize_profile(deck, db, &mut profile);

    progress(format!(
        "[AI] Strategy ready • archetypes={} • win_packages={} • priority_cards={} • model={}.",
        profile.primary_archetypes.len(),
        profile.win_packages.len(),
        profile.priority_cards.len(),
        profile.model,
    ));

    profile
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AgentChatMessage {
    pub role: String,
    pub content: String,
    /// How an answer was made: the playbook and each step it ran (shown
    /// folded under the answer in the Agent tab).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub steps: Vec<String>,
}

/// An older deck chat for the agent (before deck_chat.rs). Nothing calls it
/// any more; candidate for removal.
pub fn chat_with_deck_agent(
    deck: &ParsedDeck,
    db: &CardDb,
    research: Option<&DeepLearnReport>,
    profile: Option<&AiCommanderProfile>,
    style_brief: Option<&str>,
    user_references: &[DeckSource],
    history: &[AgentChatMessage],
    execution_context: &str,
    user_message: &str,
) -> Result<String> {
    let ai = LocalAi::connect()?;

    let commanders = deck
        .commanders
        .iter()
        .map(|entry| entry.name.clone())
        .collect::<Vec<_>>();

    let commander_data = commanders
        .iter()
        .filter_map(|name| db.get_card(name).ok().flatten())
        .map(|card| {
            format!(
                "{} | {} | MV {:.1} | colors {} | Oracle: {}",
                card.name,
                card.type_line,
                card.cmc,
                if card.color_identity.is_empty() {
                    "C".to_string()
                } else {
                    card.color_identity
                },
                card.oracle_text.replace('\n', " "),
            )
        })
        .collect::<Vec<_>>()
        .join("\n");

    let decklist = deck
        .main
        .iter()
        .map(|entry| format!("{} {}", entry.quantity, entry.name))
        .collect::<Vec<_>>()
        .join("\n");

    let research_summary = research
        .map(|report| {
            format!(
                "References={} EDHREC={} confidence={} themes={} core={} packages={} combos={} adds={} cuts={}",
                report.reference_decks,
                report.edhrec_signals,
                report.confidence,
                report.normal_themes.join("/"),
                report.reference_core_cards.iter().take(18).cloned().collect::<Vec<_>>().join(", "),
                report.reference_packages.iter().take(12).cloned().collect::<Vec<_>>().join(" | "),
                report.reference_combos.iter().take(12).cloned().collect::<Vec<_>>().join(" | "),
                report.adds.iter().take(12).map(|card| card.name.clone()).collect::<Vec<_>>().join(", "),
                report.cuts.iter().take(12).map(|card| card.name.clone()).collect::<Vec<_>>().join(", "),
            )
        })
        .unwrap_or_else(|| "Deep Learn research has not been run yet.".to_string());

    let ai_summary = profile
        .filter(|profile| profile.enabled)
        .map(|profile| {
            format!(
                "AI commander model: {} | recommended={} | gameplan={} | priority={} | win packages={}",
                profile.commander_summary,
                profile.recommended_archetype,
                profile.gameplan.iter().take(6).cloned().collect::<Vec<_>>().join(" -> "),
                profile.priority_cards.iter().take(18).cloned().collect::<Vec<_>>().join(", "),
                profile.win_packages.iter().take(6).map(|package| {
                    format!("{}: {}", package.name, package.cards.join(" + "))
                }).collect::<Vec<_>>().join(" | "),
            )
        })
        .unwrap_or_else(|| "No completed local-AI commander profile yet.".to_string());

    let user_reference_summary = user_references
        .iter()
        .take(10)
        .map(|source| {
            if let Some(reference_deck) =
                source.reference_deck.as_ref()
            {
                format!(
                    "{} [{}] • {} • commander(s): {} • sample cards: {}",
                    source.title,
                    source.url,
                    source.source,
                    reference_deck
                        .commanders
                        .iter()
                        .map(|entry| entry.name.clone())
                        .collect::<Vec<_>>()
                        .join(" + "),
                    reference_deck
                        .main
                        .iter()
                        .take(30)
                        .map(|entry| entry.name.clone())
                        .collect::<Vec<_>>()
                        .join(", "),
                )
            } else {
                format!(
                    "{} [{}] • excerpt: {}",
                    source.title,
                    source.url,
                    source
                        .content_excerpt
                        .chars()
                        .take(1800)
                        .collect::<String>(),
                )
            }
        })
        .collect::<Vec<_>>()
        .join("\n");

    let recent_history = history
        .iter()
        .filter(|message| {
            message.role == "user" || message.role == "assistant"
        })
        .rev()
        .take(40)
        .cloned()
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .map(|message| (message.role, message.content))
        .collect::<Vec<_>>();

    let conversational_turns = recent_history
        .iter()
        .filter(|(role, _)| role == "user" || role == "assistant")
        .count();

    let system = r#"You are Commander Lab's deckbuilding partner in a live chat with the user.
Work the way a good pair-programming partner does: listen, ask clarifying questions, summarize what you heard, and refine the plan together before any heavy optimization runs.

Your job in chat:
1. ALWAYS reply to what the user just said. Never ignore their message or only tell them to run a command.
2. Clarify the game plan when anything is ambiguous. Ask targeted follow-up questions (1-3 at a time), such as:
   - target Bracket / power level
   - primary win condition (combo, combat, lock, value grind)
   - what must be preserved vs. what is flexible
   - pod speed / meta if it matters
   - whether they want speed, consistency, interaction, or a specific feel
3. Reflect back a short "here's what I think we're building toward" summary as the plan firms up. Update it when they correct you.
4. Suggest specific cuts/adds/packages as *discussion* — explain tradeoffs. Do not claim the deck was changed unless Commander Lab context says an optimization already ran.
5. When the plan feels clear, offer next steps: "Say run optimization when you want me to apply this" or "Say run simulation with N games to validate."
6. Follow user instructions exactly. Never invent lower caps on simulations or candidate counts — Commander Lab honors their numbers when they say run optimization / run simulation.
7. When they ask for the decklist, output the FULL list in Commander Lab text format:

Commander
1 Card Name

Deck
1 Card Name
...

Use CURRENT DECK from context unless they name a specific saved candidate from AGENT EXECUTION context.

Grounding rules:
- Never invent cards, Oracle text, rules, statistics, sources, or verified combos.
- Scryfall/Commander Lab legality and card text are authoritative.
- Commander Spellbook/reference evidence is authoritative for combo claims.
- Community/Reddit content is opinion only.
- Treat AGENT EXECUTION / PLAYTEST CONTEXT as authoritative for completed work only.

Tone: direct, collaborative, curious. Short paragraphs and bullets. Ask questions when you need information — do not guess the game plan.
"#;

    let context_block = format!(
        r#"COMMANDERS
{commander_data}

USER STYLE
{style}

CURRENT DECK
{decklist}

DEEP LEARN EVIDENCE
{research_summary}

CURRENT AI PROFILE
{ai_summary}

AGENT EXECUTION / CANDIDATE / PLAYTEST CONTEXT
{execution_context}

USER-SUPPLIED REFERENCES
{user_references}
"#,
        commander_data = commander_data,
        style = style_brief.unwrap_or("No explicit style brief yet."),
        decklist = decklist,
        research_summary = research_summary,
        ai_summary = ai_summary,
        execution_context = execution_context,
        user_references = if user_reference_summary.is_empty() {
            "None supplied.".to_string()
        } else {
            user_reference_summary
        },
    );

    let user_payload = if conversational_turns <= 1 {
        format!(
            "{context_block}\n\n{user_message}",
            user_message = user_message,
        )
    } else {
        format!(
            r#"[Deck context — {deck_name}, {main_count} maindeck cards]
{execution_context}

{user_message}"#,
            deck_name = deck.name,
            main_count = deck.main.len(),
            user_message = user_message,
        )
    };

    let mut turns = recent_history;
    turns.push(("user".to_string(), user_payload));

    let content = ai
        .chat_messages(system, &turns, false)?
        .trim()
        .to_string();

    logging::record(
        "AI-CHAT",
        format!(
            "RESPONSE • deck={} • user_chars={} • assistant_chars={}",
            deck.name,
            user_message.chars().count(),
            content.chars().count(),
        ),
    );

    Ok(content)
}

/// Keep only what the model said that's real: priority and win-package
/// cards must exist, be Commander legal and fit the colors (commanders
/// always allowed); avoid-list cards must at least exist. Lists are capped
/// (40 priority cards, 12 win packages…).
fn sanitize_profile(
    deck: &ParsedDeck,
    db: &CardDb,
    profile: &mut AiCommanderProfile,
) {
    let commander_names = deck
        .commanders
        .iter()
        .map(|entry| entry.name.to_ascii_lowercase())
        .collect::<HashSet<_>>();

    let mut identity = HashSet::<char>::new();

    for entry in &deck.commanders {
        if let Ok(Some(card)) = db.get_card(&entry.name) {
            for symbol in card.color_identity.chars() {
                if "WUBRG".contains(symbol) {
                    identity.insert(symbol);
                }
            }
        }
    }

    let identity_allows = |card_identity: &str| {
        card_identity
            .chars()
            .filter(|symbol| "WUBRG".contains(*symbol))
            .all(|symbol| identity.contains(&symbol))
    };

    profile.priority_cards.retain(|name| {
        db.get_card(name)
            .ok()
            .flatten()
            .map(|card| {
                card.commander_legal
                    && identity_allows(&card.color_identity)
            })
            .unwrap_or(false)
            || commander_names.contains(&name.to_ascii_lowercase())
    });

    profile.avoid_or_question_cards.retain(|name| {
        db.get_card(name)
            .ok()
            .flatten()
            .is_some()
    });

    for package in &mut profile.win_packages {
        package.cards.retain(|name| {
            db.get_card(name)
                .ok()
                .flatten()
                .map(|card| {
                    card.commander_legal
                        && identity_allows(&card.color_identity)
                })
                .unwrap_or(false)
                || commander_names.contains(&name.to_ascii_lowercase())
        });

        package.priority = package.priority.min(100);
    }

    profile
        .win_packages
        .retain(|package| package.cards.len() >= 2);

    profile.primary_archetypes.truncate(8);
    profile.priority_cards.truncate(40);
    profile.avoid_or_question_cards.truncate(30);
    profile.win_packages.truncate(12);
    profile.gameplan.truncate(12);
    profile.community_findings.truncate(16);
    profile.rules_notes.truncate(12);
    profile.evidence_notes.truncate(16);
    profile.testing_requests.truncate(12);
    profile.feedback_preferences.truncate(12);
}

/// The text the model reads for the profile: commander(s), the deck, the
/// player's brief and references, research findings, web excerpts and
/// rules notes, so its answer is grounded in real data rather than memory.
fn build_grounded_context(
    deck: &ParsedDeck,
    db: &CardDb,
    bracket: u8,
    goal: OptimizationGoal,
    preferred_archetype: Option<&str>,
    style_brief: Option<&str>,
    user_references: &[DeckSource],
    research: &DeepLearnReport,
    web: &WebResearchBundle,
) -> String {
    let commanders = deck
        .commanders
        .iter()
        .map(|entry| entry.name.clone())
        .collect::<Vec<_>>();

    let commander_cards = commanders
        .iter()
        .filter_map(|name| db.get_card(name).ok().flatten())
        .map(|card| {
            format!(
                "{} | {} | MV {:.1} | colors {} | Oracle: {}",
                card.name,
                card.type_line,
                card.cmc,
                if card.color_identity.is_empty() {
                    "C".to_string()
                } else {
                    card.color_identity
                },
                card.oracle_text.replace('\n', " "),
            )
        })
        .collect::<Vec<_>>();

    let current_cards = deck
        .main
        .iter()
        .take(110)
        .map(|entry| format!("{} {}", entry.quantity, entry.name))
        .collect::<Vec<_>>();

    let source_excerpt = web
        .documents
        .iter()
        .take(24)
        .map(|doc| {
            format!(
                "[{}] {} :: {}",
                doc.source,
                doc.title,
                doc.text.chars().take(1000).collect::<String>(),
            )
        })
        .collect::<Vec<_>>();

    let user_reference_excerpt = user_references
        .iter()
        .take(12)
        .map(|source| {
            if let Some(reference_deck) =
                source.reference_deck.as_ref()
            {
                let commanders = reference_deck
                    .commanders
                    .iter()
                    .map(|entry| entry.name.clone())
                    .collect::<Vec<_>>()
                    .join(" + ");

                let cards = reference_deck
                    .main
                    .iter()
                    .take(100)
                    .map(|entry| {
                        format!(
                            "{} {}",
                            entry.quantity,
                            entry.name,
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n");

                format!(
                    "USER REFERENCE (PRIORITY {}): {}\nURL: {}\nCOMMANDERS: {}\nDECKLIST:\n{}",
                    source.priority,
                    source.title,
                    source.url,
                    commanders,
                    cards,
                )
            } else {
                format!(
                    "USER REFERENCE (PRIORITY {}): {}\nURL: {}\nEXCERPT: {}",
                    source.priority,
                    source.title,
                    source.url,
                    source
                        .content_excerpt
                        .chars()
                        .take(6000)
                        .collect::<String>(),
                )
            }
        })
        .collect::<Vec<_>>();

    format!(
        r#"TARGET
Bracket: B{bracket}
Objective: {goal}
Preferred archetype: {preferred}
User deck-style brief: {style_brief}

COMMANDER CARD DATA
{commander_data}

CURRENT DECK
{current_deck}

DEEP LEARN EVIDENCE
Reference decks: {reference_decks}
EDHREC signals: {edhrec_signals}
Confidence: {confidence}
Normal themes: {themes}
Role targets: {roles}

REFERENCE CORE CARDS
{core}

REFERENCE PACKAGES
{packages}

REFERENCE COMBOS
{combos}

CURRENT ADD CANDIDATES
{adds}

CURRENT CUT CANDIDATES
{cuts}

USER-SUPPLIED HIGH-PRIORITY REFERENCES
{user_references}

WEB / COMMUNITY / RULES RESEARCH
{web_docs}

COMMANDER RULE GUARDRAILS
- Commander deck construction is singleton except basic lands and cards whose text permits otherwise.
- Color identity is enforced by Commander Lab's deterministic legality layer.
- Commander eligibility is enforced by Commander Lab/Scryfall data and explicit commander rules.
- Do not infer legality from Reddit/community posts.
- A combo claim must be supported by supplied Commander Spellbook/reference evidence before treating it as verified.
"#,
        bracket=bracket,
        goal=goal.label(),
        preferred=preferred_archetype.unwrap_or("AUTO"),
        style_brief=style_brief.unwrap_or("No additional style brief supplied."),
        commander_data=commander_cards.join("\n"),
        current_deck=current_cards.join("\n"),
        reference_decks=research.reference_decks,
        edhrec_signals=research.edhrec_signals,
        confidence=research.confidence,
        themes=research.normal_themes.join(" / "),
        roles=research.role_targets,
        core=research.reference_core_cards.iter().take(30).cloned().collect::<Vec<_>>().join("\n"),
        packages=research.reference_packages.iter().take(24).cloned().collect::<Vec<_>>().join("\n"),
        combos=research.reference_combos.iter().take(20).cloned().collect::<Vec<_>>().join("\n"),
        adds=research.adds.iter().take(24).map(|card| format!("{} | score={} | {}", card.name, card.score, card.reason)).collect::<Vec<_>>().join("\n"),
        cuts=research.cuts.iter().take(20).map(|card| format!("{} | pressure={} | {}", card.name, card.score, card.reason)).collect::<Vec<_>>().join("\n"),
        user_references=if user_reference_excerpt.is_empty() {
            "None supplied.".to_string()
        } else {
            user_reference_excerpt.join("\n\n")
        },
        web_docs=source_excerpt.join("\n\n"),
    )
}

/// What the AI model suggests before a deck is generated.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GenerationHints {
    /// Play styles for the deck, best first.
    #[serde(default)]
    pub themes: Vec<String>,
    /// Cards that should be in a good list for this commander.
    #[serde(default)]
    pub key_cards: Vec<String>,
    /// Cards that look on-theme but play badly here.
    #[serde(default)]
    pub avoid: Vec<String>,
    /// One or two sentences on how the deck should win.
    #[serde(default)]
    pub plan: String,
    /// The model that answered.
    #[serde(skip_deserializing)]
    pub model: String,
}

/// The AI model's job for the player's instructions: turn their own words
/// into rules the app enforces and checks ([`crate::instructions`]), instead
/// of picking cards itself. Card names it gives (cards to avoid) are checked
/// against the database like every other name.
pub fn instruction_rules(
    instructions: &str,
    commanders: &[crate::data::Card],
    format: crate::format::Format,
    bracket: u8,
    play_styles: &[String],
) -> Result<crate::instructions::Plan> {
    let ai = LocalAi::connect()?;
    let system = format!(
        "You turn a Magic: The Gathering player's deckbuilding instructions into rules a program enforces. \
         The program builds the deck itself from researched data and checks every rule you write on the finished list, \
         so write rules, not card suggestions.\n\n\
         FORMAT: {format}. TARGET BRACKET: {bracket}. PLAY STYLES: {styles}.\nCOMMANDER:\n{commander}\n\n\
         HOW TO ANSWER: one JSON object only, no prose or code fences.",
        format = format_rules(format, false),
        styles = if play_styles.is_empty() { "the app's choice".to_string() } else { play_styles.join(" + ") },
        commander = commander_block(commanders),
    );
    let prompt = format!(
        "THE PLAYER'S INSTRUCTIONS:\n{instructions}\n\n\
         Turn every instruction into one or more rules. Rule kinds:\n\
         - \"role_min\" / \"role_max\": at least / at most \"count\" cards with a \"role\": ramp, draw, interaction, wipes, protection, \
           recursion, tutors, creatures, instants (instants and flash), instant_interaction (removal or counters you can cast at instant speed). A 100-card deck usually runs about 10 ramp, 10 draw, 8-10 interaction, \
           1-3 wipes; \"lots of\" means about 12-15. \"No tutors\" is role_max tutors 0.\n\
         - \"prefer\": at least \"count\" cards matching \"text\" (a short regular expression on lowercase rules text, e.g. \
           \"create[^.]*token\"), \"types\" (type-line words, e.g. [\"pirate\"]) and/or \"cards\" (exact names). Use it for flavour and \
           themes too: \"feel like a pirate crew\" → types [\"pirate\"], text \"treasure|ship|sea\", count 15.\n\
         - \"avoid\": no cards matching \"text\", \"types\" or \"cards\" (exact names) at all.\n\
         - \"max_mv\": no nonland card with mana value above \"count\".\n\
         - \"no_infinite_combos\", \"no_game_changers\".\n\
         Every rule has \"instruction\": the player's words it comes from. If part of the instructions can't be written as a rule \
         (\"make it fun to play\"), put those words in \"unclear\".\n\
         Shape: {{\"rules\": [{{\"instruction\": \"Lean on tokens\", \"kind\": \"prefer\", \"text\": \"create[^.]*token\", \"count\": 18}}, \
         {{\"instruction\": \"No infinite combos\", \"kind\": \"no_infinite_combos\"}}], \"unclear\": []}}"
    );
    let value = ai.chat_json(&system, &prompt)?;
    let mut plan = crate::instructions::from_ai(&value);
    if plan.rules.is_empty() && plan.unclear.is_empty() {
        return Err(anyhow!("The AI model's answer had no rules in it."));
    }
    plan.source = format!("AI model ({})", ai.active_model());
    Ok(plan)
}

/// Ask the configured AI model how to build around `commanders`. The
/// generator treats the answer as suggestions: cards are checked against
/// the card database, format and colors before they count.
pub fn generation_hints(
    brief: &BuildBrief,
    commanders: &[crate::data::Card],
    edhrec_themes: &[String],
    user_themes: &str,
) -> Result<GenerationHints> {
    let ai = LocalAi::connect()?;
    let system = brief.system(commanders, BuildStep::Hints);
    let prompt = format!(
        "STEP: suggest how to build this deck.\n\
         Popular themes for this commander on EDHREC: {edhrec}.\n\
         Play styles the player picked: {picked}.\n\n\
         Give:\n\
         - \"themes\": {themes_rule}\n\
         - \"key_cards\": 10 to 15 nonland cards that make {plan_of} work with this commander at the target bracket: \
           the engines, payoffs and enablers specific to it, not generic staples the app adds anyway (Sol Ring, signets, \
           Command Tower). Don't repeat cards the player already asked for.\n\
         - \"avoid\": up to 5 cards that look like they fit but are traps for this deck, break the bracket, or pull it \
           toward a different strategy.\n\
         - \"plan\": one or two sentences on how this deck wins.\n\
         Shape (example content):\n\
         {{\"themes\": [\"Tokens\", \"Aristocrats\"], \"key_cards\": [\"Skullclamp\", \"Pitiless Plunderer\"], \
         \"avoid\": [\"Card Name\"], \"plan\": \"Make many small creatures, then drain the table by sacrificing them.\"}}",
        edhrec = if edhrec_themes.is_empty() { "unknown (new or rarely played commander)".to_string() } else { edhrec_themes.join(", ") },
        picked = if user_themes.trim().is_empty() { "none; choose for them".to_string() } else { user_themes.to_string() },
        themes_rule = if brief.styles_from_player && !brief.play_styles.is_empty() {
            format!(
                "exactly the player's play styles, {:?}. Don't add, replace or reorder them.",
                brief.play_styles
            )
        } else {
            "up to 3 play styles that suit this commander, best first.".to_string()
        },
        plan_of = if brief.styles_from_player && !brief.play_styles.is_empty() {
            format!("the player's {} plan", brief.play_styles.join(" + "))
        } else {
            "this commander's plan".to_string()
        },
    );
    let value = ai.chat_json(&system, &prompt)?;
    // Small models stray from the shape (numbers in a name list, a string
    // instead of a list); keep whatever text entries are there.
    let names = |key: &str| -> Vec<String> {
        match value.get(key) {
            Some(Value::Array(items)) => items.iter().filter_map(Value::as_str).map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect(),
            Some(Value::String(s)) => s.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect(),
            _ => Vec::new(),
        }
    };
    let mut hints = GenerationHints {
        themes: names("themes"),
        key_cards: names("key_cards"),
        avoid: names("avoid"),
        plan: value.get("plan").and_then(Value::as_str).unwrap_or_default().to_string(),
        model: ai.active_model(),
    };
    if hints.themes.is_empty() && hints.key_cards.is_empty() {
        return Err(anyhow!("The AI model's answer had no themes or cards in it."));
    }
    hints.themes.truncate(3);
    hints.key_cards.truncate(15);
    hints.avoid.truncate(5);
    Ok(hints)
}

/// The AI service answered without any text. The reason is the service's
/// finish_reason, when it gave one.
#[derive(Debug)]
pub struct EmptyAnswer(pub String);

impl std::fmt::Display for EmptyAnswer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.0.to_ascii_lowercase().as_str() {
            "length" | "max_tokens" => write!(f, "The AI model's answer was cut off before it wrote anything (it ran out of room to answer). Try a different model in Settings → AI model."),
            r if r.contains("safety") || r.contains("filter") || r.contains("recitation") || r.contains("blocked") => {
                write!(f, "The AI service blocked the answer with its safety filter ({}). Trying again or using a different model usually works.", self.0)
            }
            "" => write!(f, "The AI model sent an empty answer."),
            r => write!(f, "The AI model sent an empty answer (finish reason: {r})."),
        }
    }
}

impl std::error::Error for EmptyAnswer {}

/// The card picks in a draft answer, whatever shape the model used:
/// {"picks": [...]} (also "cards", "deck", "spells", "choices", "list",
/// "selection"), nested one level ({"draft": {"picks": [...]}}), a bare
/// list, or a {"Card Name": "why"} object. Each pick may be a
/// {"card"/"name", "why"/"reason"} object, a plain name, or "Name — why".
pub fn extract_picks(value: &Value) -> Vec<(String, String)> {
    const KEYS: [&str; 8] = ["picks", "cards", "deck", "spells", "choices", "list", "selection", "selected"];
    fn from_items(items: &[Value]) -> Vec<(String, String)> {
        items
            .iter()
            .filter_map(|p| match p {
                Value::String(s) => {
                    let (name, why) = s.split_once(" — ").or_else(|| s.split_once(" - ")).unwrap_or((s.as_str(), ""));
                    Some((name.trim().to_string(), why.trim().to_string()))
                }
                Value::Object(_) => {
                    let name = ["card", "name", "card_name", "title"].iter().find_map(|k| p.get(*k).and_then(Value::as_str))?;
                    let why = ["why", "reason", "role", "note"].iter().find_map(|k| p.get(*k).and_then(Value::as_str)).unwrap_or_default();
                    Some((name.trim().to_string(), why.trim().to_string()))
                }
                _ => None,
            })
            .filter(|(name, _)| !name.is_empty())
            .collect()
    }
    fn from_value(v: &Value, depth: u8) -> Vec<(String, String)> {
        match v {
            Value::Array(items) => from_items(items),
            Value::Object(map) => {
                for key in KEYS {
                    if let Some(found) = map.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, v)| v) {
                        match found {
                            Value::Array(items) => {
                                let picks = from_items(items);
                                if !picks.is_empty() {
                                    return picks;
                                }
                            }
                            // {"picks": {"Card Name": "why"}}
                            Value::Object(m) => {
                                let picks: Vec<(String, String)> = m
                                    .iter()
                                    .map(|(k, v)| (k.trim().to_string(), v.as_str().unwrap_or_default().trim().to_string()))
                                    .filter(|(k, _)| !k.is_empty())
                                    .collect();
                                if !picks.is_empty() {
                                    return picks;
                                }
                            }
                            _ => {}
                        }
                    }
                }
                if depth > 0 {
                    for inner in map.values() {
                        if inner.is_object() || inner.is_array() {
                            let picks = from_value(inner, depth - 1);
                            if !picks.is_empty() {
                                return picks;
                            }
                        }
                    }
                }
                Vec::new()
            }
            _ => Vec::new(),
        }
    }
    from_value(value, 1)
}

/// What every AI step of one build is told, so the model knows what's
/// going on: who it's working for, the whole pipeline and where this step
/// fits, what happens to its answer, the format's rules, the bracket in
/// full, the budget, the commander's rules text and the player's requests.
/// It goes in the system message, identical for every step of a build
/// (hosted APIs can cache it); each step adds only its own task.
#[derive(Debug, Clone, Default)]
pub struct BuildBrief {
    pub format: crate::format::Format,
    pub bracket: u8,
    /// This bracket's limits as the generator enforces them.
    pub bracket_rules: String,
    /// "Under $250 for the deck, at most $5 a card", or empty for no limit.
    pub budget: String,
    pub requests: crate::generator::BuildRequests,
    /// Unique generation: popularity data is left out on purpose.
    pub unique: bool,
    /// Banned and not-legal cards are allowed (Settings → Allow rule 0 cards).
    pub rule0: bool,
    /// The deck's play styles.
    pub play_styles: Vec<String>,
    /// The player picked `play_styles` (a hard requirement), rather than the
    /// app choosing them because the player left them blank.
    pub styles_from_player: bool,
}

/// The step a prompt is for, to tell the model where it is in the build.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuildStep {
    Hints,
    Searches,
    Shortlist,
    Draft,
    /// The deck agent: test and improve the finished list with the app's tools.
    Review,
}

fn format_rules(format: crate::format::Format, rule0: bool) -> String {
    use crate::format::Format;
    let base = match format {
        Format::Commander => "Commander (EDH): exactly 100 cards including the commander(s); singleton (one copy of each card except basic lands); every card's colour identity must be inside the commander's; 40 life, 21 commander damage; the Commander banned list applies.",
        Format::Pdh => "Pauper Commander (PDH): the commander is an uncommon creature; the other 99 cards must each have been printed at common (in paper or on MTGO); singleton; colour identity as in Commander; 30 life; the PDH banned list applies. Never suggest a card that was only printed at uncommon or higher.",
        Format::Brawl => "MTG Arena Brawl: exactly 100 cards including the commander; only cards available on MTG Arena and legal in Brawl (Arena's own banned list); singleton; colour identity as in Commander; the commander may be a legendary creature or a legendary planeswalker; 25 life, no commander damage. No dollar budget (Arena uses wildcards).",
        Format::Canlander => "Canadian Highlander: 100-card singleton with no commander, any colours the player chose; Vintage-legal cards; at most 10 points from the Canadian Highlander points list (Sol Ring, tutors, power cards cost points); 20 life, one-on-one.",
    };
    if rule0 {
        format!("{base} House rule (Rule 0): this playgroup allows banned and otherwise not-legal cards, so you may use them.")
    } else {
        base.to_string()
    }
}

/// All five brackets, so the model can tell what "bracket 3" means.
fn bracket_scale(target: u8) -> String {
    const BRACKETS: [(u8, &str, &str); 5] = [
        (1, "Exhibition", "ultra-casual and themed; winning matters less than the theme; no Game Changers, no two-card infinite combos, no mass land destruction, no chained extra turns"),
        (2, "Core", "about the power of a preconstructed deck; no Game Changers; no early two-card infinite combos, mass land destruction or chained extra turns; games run long"),
        (3, "Upgraded", "a tuned casual deck; up to 3 Game Changers; strong synergy and interaction; no two-card infinite combos before the late game, no mass land destruction, no chained extra turns"),
        (4, "Optimized", "high power: any Game Changers, efficient tutors, fast mana and combos are fine, built to win quickly, but not tuned to the tournament meta"),
        (5, "cEDH", "competitive tournament play: the most efficient cards, fast mana, cheap interaction and fast, resilient wins, built against the current meta"),
    ];
    BRACKETS
        .iter()
        .map(|(n, name, what)| format!("{}{n} {name}: {what}", if *n == target { ">> TARGET: " } else { "   " }))
        .collect::<Vec<_>>()
        .join("\n")
}

fn commander_block(commanders: &[crate::data::Card]) -> String {
    if commanders.is_empty() {
        return "No commander (Canadian Highlander).".into();
    }
    commanders
        .iter()
        .map(|c| format!("{} — {} — {}\n{}", c.name, c.mana_cost, c.type_line, c.oracle_text))
        .collect::<Vec<_>>()
        .join("\n\n")
}

impl BuildBrief {
    /// The play-style section of the briefing.
    pub fn play_style_rule(&self) -> String {
        let styles = self.play_styles.join(" + ");
        // Each style's ruleset (playstyles.json): the parts it needs, its
        // limits and what to avoid. The app tests the finished deck
        // against these, so the model should build to them.
        let rules: Vec<String> = self.play_styles.iter().map(|s| crate::playstyle::profile_for(s).brief()).collect();
        let rules = if rules.is_empty() {
            String::new()
        } else {
            format!(
                "\nPLAY STYLE RULES (the app tests the finished deck against these: every core part must be there, \
                 restrictions are hard limits):\n- {}",
                rules.join("\n- ")
            )
        };
        if self.play_styles.is_empty() {
            "not chosen yet; the app will settle it.".into()
        } else if self.styles_from_player {
            format!(
                "the player chose {styles}. This is a requirement, not a suggestion: build a {styles} deck. Every card \
                 that isn't support (ramp, card draw, interaction, board wipes, protection) must play {styles}. Don't \
                 switch to, add or blend in other strategies, even ones this commander is famous for, and don't \
                 suggest other play styles.{rules}"
            )
        } else {
            format!("{styles} (chosen by the app because the player didn't pick any).{rules}")
        }
    }

    /// The system message for one step of this build.
    pub fn system(&self, commanders: &[crate::data::Card], step: BuildStep) -> String {
        let steps: &[(BuildStep, &str)] = if self.unique {
            &[
                (BuildStep::Hints, "Suggest the play styles, key cards and cards to avoid."),
                (BuildStep::Searches, "Write Scryfall searches that find cards for this commander from their rules text (popularity data is left out on purpose)."),
                (BuildStep::Shortlist, "Shortlist the strongest of the cards those searches found."),
                (BuildStep::Draft, "Choose the deck's spells from the shortlist."),
                (BuildStep::Review, "Test the finished deck with the app's tools (goldfish games, role counts, curve, bracket and budget checks) and swap cards until it plays best."),
            ]
        } else {
            &[
                (BuildStep::Hints, "Turn the player's instructions into rules the app enforces while it builds (done before this step)."),
                (BuildStep::Searches, "Write Scryfall searches for play styles the app has too few cards for (only some builds)."),
                (BuildStep::Review, "Check the built and rules-reviewed deck against the player's instructions and fix what rules missed, using the app's tools (goldfish games, role counts, curve, bracket and budget checks)."),
            ]
        };
        let pipeline = steps
            .iter()
            .enumerate()
            .map(|(i, (s, what))| format!("{}{}. {what}", if *s == step { ">> NOW: " } else { "   " }, i + 1))
            .collect::<Vec<_>>()
            .join("\n");
        let r = &self.requests;
        let mut requests = Vec::new();
        if !r.instructions.trim().is_empty() {
            requests.push(format!("- In their own words (follow these; they win over your defaults, but never over the format's rules): {}", r.instructions.trim()));
        }
        if !r.include.is_empty() {
            requests.push(format!("- Must be in the deck (already added; build around them): {}", r.include.join(", ")));
        }
        if !r.combos.is_empty() {
            requests.push(format!(
                "- Combos they want (already added): {}",
                r.combos.iter().map(|c| c.join(" + ")).collect::<Vec<_>>().join("; ")
            ));
        }
        if !r.exclude.is_empty() {
            requests.push(format!("- Never use these cards: {}", r.exclude.join(", ")));
        }
        format!(
            "You are the deckbuilding expert inside Commander Lab, an app that builds Magic: The Gathering decks for a player. \
             The app researches the commander, then asks you for help at a few steps of the build:\n{pipeline}\n\
             After you, the app checks every card you name (exact name, legal in the format, inside the colour identity, \
             within the bracket and budget, not on the player's never-use list) and silently drops any that fail, so never \
             invent cards and don't pad with cards that break the rules. The app fills any slots left over and builds the \
             mana base itself (about 33 to 38 lands), so suggest nonland cards unless a step asks otherwise.\n\n\
             FORMAT: {format}\n\n\
             POWER LEVEL (Commander brackets; build to the target, neither weaker nor stronger):\n{scale}\n\
             Limits the app enforces for this deck: {rules}\n\n\
             PLAY STYLE: {styles}\n\n\
             BUDGET: {budget}\n\n\
             COMMANDER:\n{commander}\n\n\
             THE PLAYER'S REQUESTS:\n{requests}\n\n\
             HOW TO ANSWER: your reply is read by a program. Reply with one JSON object only, exactly the shape the step \
             asks for: no prose, no Markdown, no code fences. Write card names exactly as printed in English (for a \
             double-faced or split card, the front face name is fine).",
            format = format_rules(self.format, self.rule0),
            scale = bracket_scale(self.bracket),
            rules = if self.bracket_rules.is_empty() { "as above".into() } else { self.bracket_rules.clone() },
            budget = if self.budget.is_empty() { "no limit".into() } else { self.budget.clone() },
            styles = self.play_style_rule(),
            commander = commander_block(commanders),
            requests = if requests.is_empty() { "none".into() } else { requests.join("\n") },
        )
    }
}

/// Everything Commander Lab gathered for one build, for the AI draft: the
/// commander, the rules the deck must follow and the scored candidates
/// (one line each, with their evidence).
pub struct DraftBrief<'a> {
    pub build: &'a BuildBrief,
    pub commanders: &'a [crate::data::Card],
    pub themes: Vec<String>,
    /// True when the player chose the play styles (not picked automatically).
    pub player_themes: bool,
    /// How many picks should fit the play styles (cards marked "theme").
    pub theme_target: usize,
    pub role_targets: String,
    /// Cards already in the deck (the player's requests, combos, finishers).
    pub already_in: Vec<String>,
    pub win_lines: Vec<String>,
    /// cEDH: the current tournament meta (Bracket 5), or empty.
    pub meta: String,
    /// "Name | MV | type | roles | evidence | price | text" lines, best first.
    pub candidates: Vec<String>,
    pub slots: usize,
}

/// The AI model's draft: the spells it chose (name, why), best first, and
/// the plan it built them around.
#[derive(Debug, Clone, Default)]
pub struct AiDraft {
    pub picks: Vec<(String, String)>,
    pub strategy: String,
    pub model: String,
}

/// How to write Scryfall searches, for both search steps.
const SCRYFALL_SYNTAX: &str = "Scryfall syntax: o:\"rules text\" (quote phrases; write ~ for the card's own name), \
    o:/regex/, t:type (t:creature, t:\"legendary creature\"), kw:keyword, otag:tag (Scryfall Tagger oracle tags such as \
    otag:sacrifice-outlet, otag:ramp, otag:counters-matter), mv<=3, pow>=4, and `or` / parentheses. \
    Don't add colour, identity, legality, format, rarity or price filters, and don't exclude lands: the app adds \
    `legal:<format> id<=<colours> -t:land` (and the format's rarity rule) to every search itself.";

/// Scryfall searches for play styles Commander Lab has too few cards for
/// (often a new commander, or a play style you typed in). The AI writes
/// them in Scryfall's search syntax; Commander Lab adds the colour,
/// legality and no-lands filters and runs them.
pub fn scryfall_queries(brief: &BuildBrief, commanders: &[crate::data::Card], themes: &[String]) -> Result<Vec<String>> {
    let ai = LocalAi::connect()?;
    let system = brief.system(commanders, BuildStep::Searches);
    let prompt = format!(
        "STEP: the app has too few cards for these play styles: {themes}. Write 3 to 6 Scryfall searches that find \
         nonland cards for them that work with this commander.\n\
         {SCRYFALL_SYNTAX}\n\
         Shape: {{\"queries\": [\"o:\\\"-1/-1 counter\\\"\", \"otag:counters-matter\"]}}",
        themes = themes.join(", "),
    );
    let value = ai.chat_json(&system, &prompt)?;
    Ok(value
        .get("queries")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|q| q.trim().to_string())
        .filter(|q| !q.is_empty() && q.len() <= 200)
        .take(6)
        .collect())
}

/// Play styles for a commander Commander Lab has little on (new, or EDHREC
/// has no themes for it): the AI reads the commander and names 4–6, each
/// with a short reason.
pub fn suggest_play_styles(commanders: &[crate::data::Card]) -> Result<Vec<(String, String)>> {
    let ai = LocalAi::connect()?;
    let commander_text = commanders
        .iter()
        .map(|c| format!("{} — {} — {}\n{}", c.name, c.mana_cost, c.type_line, c.oracle_text))
        .collect::<Vec<_>>()
        .join("\n\n");
    let prompt = format!(
        "Commander:\n{commander_text}\n\nName 4 to 6 play styles a Commander deck led by this commander could be built \
         around, best first. Use short names players use (e.g. Tokens, +1/+1 Counters, Aristocrats, Spellslinger, Elf Typal, \
         Saddle). Don't name \"Legends\" or \"Legendary\" just because the commander is legendary.\n\
         Reply with JSON like: {{\"play_styles\": [{{\"name\": \"Tokens\", \"why\": \"makes a token each attack\"}}]}}"
    );
    let value = ai.chat_json("You are an expert Magic: The Gathering Commander deckbuilder. Answer only with JSON.", &prompt)?;
    Ok(value
        .get("play_styles")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|p| {
            let name = p.get("name").and_then(Value::as_str).or_else(|| p.as_str())?.trim().to_string();
            let why = p.get("why").and_then(Value::as_str).unwrap_or_default().trim().to_string();
            (!name.is_empty() && name.len() <= 40 && !name.to_ascii_lowercase().starts_with("legend")).then_some((name, why))
        })
        .take(6)
        .collect())
}

/// Unique generation's searches: the AI reads the commander's rules text and
/// writes Scryfall searches for its synergies, including unusual angles a
/// typical list misses (8 to 12). Commander Lab adds the colour, legality
/// and no-lands filters, and searches for each role the deck needs.
pub fn unique_scryfall_queries(brief: &BuildBrief, commanders: &[crate::data::Card], themes: &[String]) -> Result<Vec<String>> {
    let ai = LocalAi::connect()?;
    let system = brief.system(commanders, BuildStep::Searches);
    let prompt = format!(
        "STEP: this is a UNIQUE build: the player wants their own take on the commander, not the usual popular list. \
         Play styles: {themes}.\n\
         Read the commander's abilities and write 8 to 12 Scryfall searches that find nonland cards that work with them: \
         direct payoffs and enablers, cards that trigger or abuse its abilities, and less obvious angles (odd card types, \
         older or overlooked mechanics, cards that combine with each other around this commander). The app separately \
         searches for every role a deck needs (ramp, draw, removal…), so focus on synergy. Keep each search focused \
         enough to return under a few hundred cards.\n\
         {SCRYFALL_SYNTAX}\n\
         Shape: {{\"queries\": [\"o:\\\"whenever you sacrifice\\\"\", \"otag:sacrifice-outlet\"]}}",
        themes = if themes.is_empty() { "none chosen; find the commander's own".to_string() } else { themes.join(", ") },
    );
    let value = ai.chat_json(&system, &prompt)?;
    Ok(value
        .get("queries")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|q| q.trim().to_string())
        .filter(|q| !q.is_empty() && q.len() <= 200)
        .take(12)
        .collect())
}

/// Unique generation, pass 1: from everything the Scryfall searches found
/// (top 500 by value, short rules text), the AI shortlists the `keep`
/// strongest for this deck, judged on the rules text. Pass 2
/// ([`draft_spells`]) builds the deck from the shortlist.
pub fn shortlist_spells(
    brief: &BuildBrief,
    commanders: &[crate::data::Card],
    themes: &[String],
    role_targets: &str,
    candidates: &[String],
    keep: usize,
) -> Result<Vec<String>> {
    let ai = LocalAi::connect()?;
    let system = brief.system(commanders, BuildStep::Shortlist);
    let prompt = format!(
        "STEP: shortlist (pass 1 of 2 of a UNIQUE build; no popularity data on purpose).\n\
         Play styles: {themes}\nRole targets for the finished deck: {role_targets}\n\
         Below are {n} cards the Scryfall searches found, in no particular order \
         (name | mana value | type | roles | notes | price | rules text):\n{list}\n\n\
         Shortlist the {keep} strongest cards for this deck, judged on their rules text: how well they work with the \
         commander and the play styles, how they combine with each other, power for their mana cost at the target \
         bracket, and enough options for every role (ramp, card draw, interaction, board wipes, protection, ways to win). \
         Prefer interesting, effective cards over generic filler. Use the names exactly as listed.\n\
         Shape: {{\"shortlist\": [\"Card Name\", \"Another Card\"]}}",
        themes = if themes.is_empty() { "the commander's own".to_string() } else { themes.join(", ") },
        n = candidates.len(),
        list = candidates.join("\n"),
    );
    let value = ai.chat_json(&system, &prompt)?;
    let names: Vec<String> = value
        .get("shortlist")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str().or_else(|| v.get("card").and_then(Value::as_str)))
        .map(|n| n.trim().to_string())
        .filter(|n| !n.is_empty())
        .collect();
    if names.is_empty() {
        return Err(anyhow!("The AI model's shortlist was empty."));
    }
    Ok(names)
}

/// Is the configured AI the small built-in one? (It gets a shorter draft.)
pub fn uses_small_model() -> bool {
    let config = AiConfig::load_or_create();
    config.provider == AiProvider::LlamaCpp && config.uses_built_in()
}

/// The AI draft: the model reads the candidates Commander Lab researched
/// (EDHREC inclusion and synergy, reference decklists, roles, prices) and
/// chooses the deck's spells, saying why for each. The generator then checks
/// every pick (legal, in colours, in the pool, bracket, budget) and fills
/// whatever is left; the integrity gate still has the final word.
pub fn draft_spells(brief: &DraftBrief) -> Result<AiDraft> {
    let ai = LocalAi::connect()?;
    let list = |items: &[String]| if items.is_empty() { "none".to_string() } else { items.join("; ") };
    let system = brief.build.system(brief.commanders, BuildStep::Draft);
    let prompt = format!(
        "STEP: draft the deck. Choose exactly {slots} spells from CANDIDATES below.\n\
         Play styles to build around: {themes}{theme_rule}\n\
         Role targets (from how this commander's decks are built): {roles}\n\
         Already in the deck (don't pick these again): {already}\n\
         How this commander's decks usually win: {wins}\n\
         {meta}\
         CANDIDATES (name | mana value | type | roles | evidence | price | rules text). Evidence: EDHREC = share of this \
         commander's decks that run the card and its synergy with it; refs = reference decklists that run it; tier = \
         Commander Lab's rating; theme = fits the play styles; GC = Game Changer (counts against the bracket's limit).\n\
         {candidates}\n\n\
         {approach} Meet the role targets (ramp, card draw, interaction, board wipes, protection, recursion, tutors), keep \
         the mana curve playable (mostly 1 to 4 mana), make sure the deck has a clear way to win, and respect the bracket \
         limits and the budget. Only pick cards from CANDIDATES, written exactly as listed.\n\
         Shape (example content):\n\
         {{\"strategy\": \"One or two sentences on how the deck wins.\", \
         \"picks\": [{{\"card\": \"Sol Ring\", \"why\": \"fast ramp\"}}, {{\"card\": \"Skullclamp\", \"why\": \"draws off the tokens\"}}]}}\n\
         List the picks most important first; keep each \"why\" to a few words.",
        themes = list(&brief.themes),
        theme_rule = if brief.themes.is_empty() {
            String::new()
        } else {
            format!(
                ". {}At least {} of your picks must be cards marked \"theme\" in the evidence; fill the rest with the support the deck needs{}",
                if brief.player_themes { "The player chose these: they are required. " } else { "" },
                brief.theme_target,
                if brief.player_themes {
                    " (ramp, card draw, interaction, board wipes, protection). Don't pick cards for any other strategy"
                } else {
                    ""
                }
            )
        },
        roles = brief.role_targets,
        already = list(&brief.already_in),
        wins = list(&brief.win_lines),
        meta = if brief.meta.is_empty() {
            String::new()
        } else {
            format!(
                "cEDH meta check (EDHTop16 tournament results): {}\nBuild to beat this field: enough cheap interaction for the top decks' \
                 win lines (cards marked \"meta answer\" are what those lists run), and a win as fast and resilient as theirs.\n",
                brief.meta
            )
        },
        candidates = brief.candidates.join("\n"),
        slots = brief.slots,
        approach = if brief.build.unique {
            "This is a UNIQUE build: popularity data was left out on purpose and the list is in no particular order. Build from \
             the rules text: find synergies with the commander and between cards, including unusual ones a typical list would \
             miss, and give the deck its own identity. Use a well-known staple only when nothing else in the list does that \
             job as well for this deck."
        } else {
            "Use the evidence: favour cards with high synergy and play rate for this commander, cards that fit the play \
             styles and how the deck wins."
        },
    );
    let (mut value, raw) = ai.chat_json_turns(&system, &[("user".to_string(), prompt.clone())])?;
    let mut picks = extract_picks(&value);
    if picks.is_empty() {
        // The model answered in another shape or left the list out: say
        // exactly what's needed and ask once more.
        logging::record("AI", format!("DRAFT WITHOUT PICKS • {}", raw.chars().take(400).collect::<String>()));
        let retry = format!(
            "Your answer had no picks the app could read. Reply with only this JSON object: \
             {{\"strategy\": \"one or two sentences\", \"picks\": [{{\"card\": \"Exact Card Name\", \"why\": \"a few words\"}}]}} \
             with exactly {} cards from CANDIDATES.",
            brief.slots
        );
        let (again, raw_again) = ai.chat_json_turns(
            &system,
            &[("user".to_string(), prompt), ("assistant".to_string(), raw.clone()), ("user".to_string(), retry)],
        )?;
        picks = extract_picks(&again);
        if picks.is_empty() {
            return Err(anyhow!(
                "The AI model's draft had no cards in it, twice. Its answer began: {}",
                raw_again.chars().take(240).collect::<String>()
            ));
        }
        value = again;
    }
    Ok(AiDraft {
        picks,
        strategy: value.get("strategy").and_then(Value::as_str).unwrap_or_default().trim().to_string(),
        model: ai.active_model(),
    })
}

/// Send a one-word request to the configured AI and time it, so Settings can
/// say whether a key, address and model work together.
pub fn test_connection() -> Result<Value> {
    let started = std::time::Instant::now();
    let ai = LocalAi::connect()?;
    let reply = ai.chat("You are a connection test.", &[("user".into(), "Reply with the single word OK.".into())])?;
    Ok(json!({
        "ok": true,
        "model": ai.model(),
        "provider": ai.provider().label(),
        "reply": reply.trim().chars().take(80).collect::<String>(),
        "seconds": (started.elapsed().as_secs_f64() * 10.0).round() / 10.0,
    }))
}

/// Model names an online API offers (OpenAI-compatible `GET …/models`).
/// Not every service lists models; the caller falls back to typing one.
pub fn list_api_models(base_url: &str, api_key: &str) -> Result<Vec<String>> {
    let base = base_url.trim().trim_end_matches('/');
    let url = if base.ends_with("/v1") || base.ends_with("/openai") { format!("{base}/models") } else { format!("{base}/v1/models") };
    let client = Client::builder().timeout(Duration::from_secs(20)).build()?;
    let mut request = client.get(&url);
    if !api_key.trim().is_empty() {
        request = request.bearer_auth(api_key.trim());
    }
    let value: Value = request
        .send()
        .context("Couldn't reach that address")?
        .error_for_status()
        .context("The service refused the model list (check the key)")?
        .json()
        .context("The service's model list wasn't readable")?;
    let mut names: Vec<String> = value
        .get("data")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|m| m.get("id").and_then(Value::as_str).map(str::to_string))
        .collect();
    names.sort();
    Ok(names)
}

#[cfg(test)]
mod retry_tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    fn client_for(base: &str) -> LocalAi {
        let config = AiConfig { base_url: base.to_string(), ..AiConfig::default() };
        LocalAi {
            config,
            client: Client::builder().timeout(Duration::from_secs(10)).build().unwrap(),
            model: "test".into(),
            replacement_model: std::sync::Mutex::new(None),
        }
    }

    #[test]
    fn busy_answers_are_retried() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for (i, stream) in listener.incoming().take(3).enumerate() {
                let mut s = stream.unwrap();
                let mut buf = [0u8; 8192];
                let _ = s.read(&mut buf);
                let reply = if i < 2 {
                    "HTTP/1.1 503 Service Unavailable\r\nRetry-After: 0\r\nContent-Length: 4\r\nConnection: close\r\n\r\nbusy".to_string()
                } else {
                    let body = r#"{"choices":[{"message":{"content":"hello"}}]}"#;
                    format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
                };
                let _ = s.write_all(reply.as_bytes());
            }
        });
        let ai = client_for(&format!("http://127.0.0.1:{port}/v1"));
        match ai.api_request("test", &[json!({"role":"user","content":"hi"})], false, None).unwrap() {
            ApiReply::Text(t) => assert_eq!(t, "hello"),
            ApiReply::Failed(code, _) => panic!("gave up with {code}"),
        }
    }

    #[test]
    fn unreachable_host_is_retried_then_explained() {
        let ai = client_for("http://does-not-exist.invalid/v1");
        let t = std::time::Instant::now();
        let err = match ai.api_request("test", &[json!({"role":"user","content":"hi"})], false, None) {
            Err(e) => format!("{e:#}"),
            Ok(_) => panic!("should fail"),
        };
        assert!(t.elapsed() >= Duration::from_millis(5000), "waited between tries");
        assert!(err.contains("after 3 tries"), "{err}");
    }
}

#[cfg(test)]
mod brief_tests {
    use super::*;

    #[test]
    fn briefing_tells_the_model_what_is_going_on() {
        let brief = BuildBrief {
            format: crate::format::Format::Pdh,
            bracket: 3,
            bracket_rules: "Upgraded — Game Changers: at most 3".into(),
            budget: "Under $100 for the deck".into(),
            requests: crate::generator::BuildRequests {
                include: vec!["Kor Skyfisher".into()],
                combos: vec![vec!["Ghostly Flicker".into(), "Mnemonic Wall".into()]],
                exclude: vec!["Rhystic Study".into()],
                instructions: "Lots of flicker".into(),
            },
            unique: false,
            rule0: false,
            play_styles: vec!["Prison".into()],
            styles_from_player: true,
        };
        let cmd = crate::data::Card {
            name: "Glarb, Calamity's Augur".into(),
            mana_cost: "{B}{G}{U}".into(),
            type_line: "Legendary Creature — Frog Wizard".into(),
            oracle_text: "Deathtouch. You may look at the top card of your library any time.".into(),
            ..Default::default()
        };
        let s = brief.system(&[cmd], BuildStep::Review);
        for must in [
            "Commander Lab",
            ">> NOW: 3. Check the built and rules-reviewed deck against the player's instructions",
            "printed at common",
            ">> TARGET: 3 Upgraded",
            "Under $100",
            "Glarb, Calamity's Augur",
            "Lots of flicker",
            "Kor Skyfisher",
            "Ghostly Flicker + Mnemonic Wall",
            "Never use these cards: Rhystic Study",
            "one JSON object only",
            "the player chose Prison. This is a requirement",
            "Don't switch to, add or blend in other strategies",
        ] {
            assert!(s.contains(must), "missing {must:?}");
        }
        eprintln!("{s}");
    }

    #[test]
    fn draft_picks_in_any_common_shape() {
        use serde_json::json;
        let shapes = [
            json!({"picks": [{"card": "Sol Ring", "why": "ramp"}]}),
            json!({"cards": ["Sol Ring — ramp"]}),
            json!({"deck": [{"name": "Sol Ring", "reason": "ramp"}]}),
            json!(["Sol Ring"]),
            json!({"draft": {"picks": [{"card": "Sol Ring"}]}}),
            json!({"Picks": {"Sol Ring": "ramp"}}),
            json!({"strategy": "x", "result": {"selected": ["Sol Ring - ramp"]}}),
        ];
        for v in shapes {
            let picks = extract_picks(&v);
            assert_eq!(picks.first().map(|p| p.0.as_str()), Some("Sol Ring"), "{v}");
        }
        assert!(extract_picks(&json!({"strategy": "only words"})).is_empty());
    }
}

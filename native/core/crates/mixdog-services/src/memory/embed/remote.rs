//! Remote embeddings for the memory index. The endpoint is pinned for the lifetime of the index.

use std::sync::Arc;
use std::time::Duration;

use mixdog_ai::registry::keys::{ApiKeyStore, KeyConfig};
use mixdog_ai::transport::{Exchange, HttpSend, Redirect, Surface, TransportKind};
use mixdog_core_api::domain::provider::WireRequest;
use mixdog_js::js_trim;
use mixdog_rt::Liveness;
use reqwest::Url;
use serde::Deserialize;
use serde_json::{Value, json};

use super::config::InputType;

pub const SETTING: &str = "desktop.memoryEmbedding";
/// An explicit switch to the local model may need to download it.
pub const LOCAL_MODEL: &str = "local";

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Selection {
    pub provider: String,
    pub model: String,
}

impl Selection {
    pub fn parse(value: &Value) -> Option<Self> {
        let selection: Self = serde_json::from_value(value.clone()).ok()?;
        let provider = selection.provider.as_str();
        let model = selection.model.as_str();
        let known_provider = matches!(provider, "openai" | "gemini" | "openrouter")
            || (provider.starts_with("custom-") && provider.len() <= 128 && provider.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-'));
        let valid_model = !model.is_empty() && model.len() <= 256 && model.bytes().all(|c| c.is_ascii_alphanumeric() || b"-_.:/@".contains(&c));
        (known_provider && valid_model).then_some(selection)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Endpoint {
    url: Url,
    gemini_model: Option<String>,
    keyless: bool,
}

impl Endpoint {
    fn new(selection: &Selection, cfg: &Value) -> Result<Self, String> {
        let (default, gemini) = match selection.provider.as_str() {
            "openai" => ("https://api.openai.com/v1", false),
            "openrouter" => ("https://openrouter.ai/api/v1", false),
            "gemini" => ("https://generativelanguage.googleapis.com/v1beta", true),
            _ if cfg["type"] == "custom" && matches!(cfg["protocol"].as_str(), Some("openai-chat" | "openai-responses")) => ("", false),
            _ => return Err("The selected provider has no supported embeddings endpoint.".into()),
        };
        let base = cfg.get("baseURL").or_else(|| cfg.get("baseUrl")).and_then(Value::as_str).filter(|v| !v.is_empty()).unwrap_or(default);
        let mut url = Url::parse(base).map_err(|_| "Invalid embedding provider base URL.".to_owned())?;
        if !matches!(url.scheme(), "https" | "http")
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
        {
            return Err("Invalid embedding provider base URL.".into());
        }
        let mut segments = url.path_segments_mut().map_err(|_| "Invalid embedding provider URL.".to_owned())?;
        segments.pop_if_empty();
        let gemini_model = if gemini {
            let id = selection.model.strip_prefix("models/").unwrap_or(&selection.model);
            if id.is_empty() || !id.bytes().all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c)) || matches!(id, "." | "..") {
                return Err("Invalid Gemini embedding model ID.".into());
            }
            segments.push("models").push(&format!("{id}:batchEmbedContents"));
            Some(format!("models/{id}"))
        } else {
            segments.push("embeddings");
            None
        };
        drop(segments);
        Ok(Self { url, gemini_model, keyless: cfg["type"] == "custom" && cfg["auth"] == "none" })
    }
}

type ProviderConfig = Arc<dyn Fn(&str) -> Option<Value> + Send + Sync>;

pub struct RemoteEmbedding {
    pub selection: Selection,
    endpoint: Result<Endpoint, String>,
    providers: ProviderConfig,
    keys: ApiKeyStore,
    http: Arc<dyn HttpSend>,
}

impl RemoteEmbedding {
    pub fn new(selection: Selection, configured: &Value, providers: ProviderConfig, keys: ApiKeyStore, http: Arc<dyn HttpSend>) -> Self {
        let endpoint = Endpoint::new(&selection, configured);
        Self { selection, endpoint, providers, keys, http }
    }

    pub fn identity(&self) -> Value {
        json!({
            "provider": self.selection.provider,
            "model": self.selection.model,
            "endpoint": self.endpoint.as_ref().ok().map(|endpoint| endpoint.url.as_str()),
            "format": "mixdog-remote-embedding-v1"
        })
    }

    pub(super) fn prepare<'a>(&self, text: &'a str) -> &'a str {
        let text = js_trim(text);
        let model = self.selection.model.trim_start_matches("models/");
        let max_bytes = if self.selection.provider == "gemini" && !model.starts_with("gemini-embedding-2") { 2_000 } else { 8_000 };
        &text[..text.floor_char_boundary(max_bytes)]
    }

    pub async fn embed(&self, texts: &[String], kind: InputType) -> Result<Vec<Arc<Vec<f32>>>, String> {
        let endpoint = self.endpoint.as_ref().map_err(Clone::clone)?;
        let gemini = endpoint.gemini_model.as_deref();
        let mut result = vec![Arc::new(Vec::new()); texts.len()];
        let nonempty: Vec<_> = texts
            .iter()
            .enumerate()
            .filter_map(|(index, text)| {
                let text = self.prepare(text);
                (!text.is_empty()).then_some((index, text))
            })
            .collect();
        for batch in nonempty.chunks(16) {
            let headers = self.headers(endpoint).await?;
            let inputs: Vec<_> = batch.iter().map(|(_, text)| text).collect();
            let body = match gemini {
                Some(model) => json!({"requests": inputs.iter().map(|text| gemini_request(model, text, kind)).collect::<Vec<_>>()}),
                None => json!({"model": self.selection.model, "input": inputs, "encoding_format": "float"}),
            };
            let response = self
                .http
                .send(
                    WireRequest {
                        transport: TransportKind::Http1,
                        method: "POST".into(),
                        url: endpoint.url.to_string(),
                        headers,
                        body: body.to_string().into_bytes(),
                    },
                    Exchange::new(Liveness::unary(Duration::from_secs(30)), Redirect::Error, Surface::FetchSignal),
                )
                .await
                .map_err(|_| "Could not reach the embedding provider.")?;
            if !response.is_success() {
                return Err(format!("Embedding provider returned HTTP {}.", response.status));
            }
            let mut response = response;
            let mut bytes = Vec::new();
            while let Some(chunk) = response.body.next().await {
                let chunk = chunk.map_err(|_| "Incomplete response from the embedding provider.")?;
                if bytes.len() + chunk.len() > 8 * 1024 * 1024 {
                    return Err("Embedding response was too large.".into());
                }
                bytes.extend_from_slice(&chunk);
            }
            let vectors = parse_response(&bytes, batch.len(), gemini.is_some()).ok_or("The embedding provider returned invalid vectors.")?;
            if result.iter().find(|vector| !vector.is_empty()).is_some_and(|vector| vector.len() != vectors[0].len()) {
                return Err("The embedding provider returned inconsistent dimensions.".into());
            }
            for ((index, _), vector) in batch.iter().zip(vectors) {
                result[*index] = Arc::new(vector);
            }
        }
        Ok(result)
    }

    async fn headers(&self, endpoint: &Endpoint) -> Result<Vec<(String, String)>, String> {
        let cfg = (self.providers)(&self.selection.provider).filter(|cfg| cfg["enabled"] == true).ok_or("Memory or the embedding provider is disabled.")?;
        if Endpoint::new(&self.selection, &cfg)? != *endpoint {
            return Err("The embedding provider endpoint changed. Restart Mixdog to use it.".into());
        }
        let mut headers = vec![("content-type".into(), "application/json".into())];
        if !endpoint.keyless {
            let field = |name: &str| cfg[name].as_str().map(str::to_owned);
            let key = self
                .keys
                .resolve(&self.selection.provider, &KeyConfig { api_key: field("apiKey"), api_key_env: field("apiKeyEnv") })
                .await
                .map_err(|_| "Could not read the embedding provider key.")?;
            if key.is_empty() {
                return Err("The embedding provider has no API key.".into());
            }
            headers.push(if endpoint.gemini_model.is_some() { ("x-goog-api-key".into(), key) } else { ("authorization".into(), format!("Bearer {key}")) });
        }
        Ok(headers)
    }
}

fn gemini_request(model: &str, text: &str, kind: InputType) -> Value {
    if model.starts_with("models/gemini-embedding-2") {
        let text = match kind {
            InputType::Query => format!("task: search result | query: {text}"),
            InputType::Document => format!("title: none | text: {text}"),
        };
        return json!({"model": model, "content": {"parts": [{"text": text}]}});
    }
    let task = if kind == InputType::Query { "RETRIEVAL_QUERY" } else { "RETRIEVAL_DOCUMENT" };
    json!({"model": model, "content": {"parts": [{"text": text}]}, "taskType": task})
}

fn parse_response(bytes: &[u8], count: usize, gemini: bool) -> Option<Vec<Vec<f32>>> {
    let response: Value = serde_json::from_slice(bytes).ok()?;
    let rows = response[if gemini { "embeddings" } else { "data" }].as_array()?;
    if rows.len() != count {
        return None;
    }
    let mut vectors = vec![Vec::new(); count];
    let mut dims = None;
    for (position, row) in rows.iter().enumerate() {
        let index = if gemini { position } else { usize::try_from(row["index"].as_u64()?).ok()? };
        let slot = vectors.get_mut(index)?;
        let values = row[if gemini { "values" } else { "embedding" }].as_array()?;
        if !slot.is_empty() || !(1..=16_000).contains(&values.len()) || dims.is_some_and(|d| d != values.len()) {
            return None;
        }
        dims = Some(values.len());
        *slot = values
            .iter()
            .map(|value| {
                let number = value.as_f64()? as f32;
                (number.is_finite() && number.abs() <= 65_504.0).then_some(number)
            })
            .collect::<Option<Vec<_>>>()?;
        if slot.iter().all(|value| *value == 0.0) {
            return None;
        }
    }
    Some(vectors)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_embeddings_are_reordered_and_invalid_dimensions_are_refused() {
        let reordered = br#"{"data":[{"index":1,"embedding":[0.0,1.0]},{"index":0,"embedding":[1.0,0.0]}]}"#;
        assert_eq!(parse_response(reordered, 2, false), Some(vec![vec![1.0, 0.0], vec![0.0, 1.0]]));
        let duplicate = br#"{"data":[{"index":0,"embedding":[1]},{"index":0,"embedding":[2]}]}"#;
        assert_eq!(parse_response(duplicate, 2, false), None);
        let mixed = br#"{"embeddings":[{"values":[1]},{"values":[1,2]}]}"#;
        assert_eq!(parse_response(mixed, 2, true), None);
    }

    #[test]
    fn uses_each_providers_embedding_endpoint_and_rejects_embedded_credentials() {
        let gemini = Selection::parse(&json!({"provider":"gemini", "model":"gemini-embedding-001"})).unwrap();
        let endpoint = Endpoint::new(&gemini, &Value::Null).unwrap();
        assert_eq!(endpoint.url.as_str(), "https://generativelanguage.googleapis.com/v1beta/models/gemini-embedding-001:batchEmbedContents");
        let openai = Selection::parse(&json!({"provider":"openai", "model":"text-embedding-3-small"})).unwrap();
        assert_eq!(Endpoint::new(&openai, &Value::Null).unwrap().url.as_str(), "https://api.openai.com/v1/embeddings");
        assert!(Endpoint::new(&openai, &json!({"baseURL":"https://user:password@example.invalid/v1"})).is_err());
    }

    #[test]
    fn gemini_models_use_their_own_retrieval_format() {
        let older = gemini_request("models/gemini-embedding-001", "test", InputType::Query);
        assert_eq!(older["taskType"], "RETRIEVAL_QUERY");
        let model = "models/gemini-embedding-2";
        let query = gemini_request(model, "test", InputType::Query);
        assert!(query.get("taskType").is_none());
        assert_eq!(query["content"]["parts"][0]["text"], "task: search result | query: test");
        let document = gemini_request(model, "test", InputType::Document);
        assert_eq!(document["content"]["parts"][0]["text"], "title: none | text: test");
    }
}

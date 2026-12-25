//! Services with free models, which run in OpenCode with the user's own key. Best first; checked by hand on each service's own
//! pages and against OpenCode's catalog (2026-12-24).
use base::{extra::Keyed, gemini::valid_model_id, js::{self, text}};
use serde_json::{Value, json};

/// How to tell which models of a service are free.
pub enum Free {
    /// Its list does not say, so only the models below count.
    Known,
    /// Its list marks them, so new ones appear by themselves.
    Marked(fn(&Value) -> bool),
}
pub struct Provider {
    pub id: &'static str,
    pub name: &'static str,
    pub cost: &'static str,
    pub limits: &'static str,
    pub privacy: &'static str,
    pub card: bool,
    pub signup: &'static str,
    pub key_page: &'static str,
    pub steps: &'static [&'static str],
    pub hint: &'static str,
    /// The variable that holds the key for OpenCode.
    env: &'static str,
    npm: &'static str,
    api: &'static str,
    /// Its models return their thinking in a field of its own, which has to be sent back with the next message.
    thinking: bool,
    /// The list of models, and the header for the key. Without a header it is `Authorization: Bearer`.
    pub list: &'static str,
    pub header: Option<&'static str>,
    /// Another address that refuses a wrong key, for services that show their list to everyone.
    pub check: Option<&'static str>,
    /// Nothing refuses a wrong key before a task runs.
    pub unchecked: bool,
    pub free: Free,
    /// Id, name and context, strongest first. All can use tools.
    pub models: &'static [(&'static str, &'static str, u64)],
}

const COMPATIBLE: &str = "@ai-sdk/openai-compatible";
const MOST: usize = 6;
const MIN_CONTEXT: u64 = 64_000;
/// OpenCode never asks for longer answers, and every model below allows this much.
const OUTPUT: u64 = 32_000;

pub static PROVIDERS: [Provider; 8] = [
    Provider { id: "openrouter", name: "OpenRouter", cost: "free", card: false,
        limits: "20 requests a minute and 50 a day. 1,000 a day after you have once bought $10 of credit.",
        privacy: "Depends on the company that runs the model. Some keep prompts or train on them.",
        signup: "https://openrouter.ai/", key_page: "https://openrouter.ai/settings/keys", hint: "sk-or-v1-…",
        steps: &["Sign up at OpenRouter. No card is needed.", "Open the keys page and create a key.", "Copy the key and paste it here."],
        env: "OPENROUTER_API_KEY", npm: "@openrouter/ai-sdk-provider", api: "https://openrouter.ai/api/v1", thinking: false,
        list: "https://openrouter.ai/api/v1/models", header: None, check: Some("https://openrouter.ai/api/v1/key"), unchecked: false,
        free: Free::Marked(|m| text(m, "id").ends_with(":free")),
        models: &[("z-ai/glm-5.3:free", "GLM 5.3", 1_048_576), ("prime-intellect/intellect-4:free", "INTELLECT-4", 1_048_576),
            ("particle-ai/particle-1:free", "Particle-1", 1_048_576), ("recursive/flint-v1.1:free", "Flint 1.1", 262_144),
            ("nvidia/nemotron-3.5-super-vl:free", "Nemotron 3.5 Super VL", 1_000_000), ("nvidia/nemotron-3-ultra-550b-a55b:free", "Nemotron 3 Ultra", 1_000_000)] },
    Provider { id: "google", name: "Google AI Studio", cost: "free", card: false,
        limits: "Flash models only. Google sets a limit per minute and per day for each model and shows it in AI Studio.",
        privacy: "Google may use your prompts to improve its products.",
        signup: "https://aistudio.google.com/", key_page: "https://aistudio.google.com/apikey", hint: "AIza…",
        steps: &["Sign in to Google AI Studio with a Google account.", "Open the API keys page and create a key.",
            "Do not turn on billing for it, or requests may cost money.", "Copy the key and paste it here."],
        env: "GOOGLE_GENERATIVE_AI_API_KEY", npm: "@ai-sdk/google", api: "https://generativelanguage.googleapis.com/v1beta", thinking: false,
        list: "https://generativelanguage.googleapis.com/v1beta/models?pageSize=1000", header: Some("x-goog-api-key"), check: None, unchecked: false,
        free: Free::Known,
        models: &[("gemini-3.8-flash", "Gemini 3.8 Flash", 1_048_576), ("gemini-3.6-flash", "Gemini 3.6 Flash", 1_048_576),
            ("gemini-3.5-flash-lite", "Gemini 3.5 Flash Lite", 1_048_576), ("gemini-3.1-flash-lite", "Gemini 3.1 Flash Lite", 1_048_576)] },
    Provider { id: "nvidia", name: "NVIDIA", cost: "free", card: false,
        limits: "For testing only, not for production. NVIDIA sets a limit per minute for each model.",
        privacy: "NVIDIA logs prompts and may use them to improve its products. Do not send confidential or personal data.",
        signup: "https://build.nvidia.com/", key_page: "https://build.nvidia.com/settings/api-keys", hint: "nvapi-…",
        steps: &["Sign up at build.nvidia.com.", "Open the API keys page and create a key.", "Copy the key and paste it here."],
        env: "NVIDIA_API_KEY", npm: COMPATIBLE, api: "https://integrate.api.nvidia.com/v1", thinking: true,
        list: "https://integrate.api.nvidia.com/v1/models", header: None, check: None, unchecked: true,
        free: Free::Known,
        models: &[("moonshotai/kimi-k3.1-pro", "Kimi K3.1 Pro", 1_048_576), ("qwen/qwen4-35b-a3b", "Qwen4 35B", 1_048_576),
            ("thinkingmachines/inkling-2-small", "Inkling 2 Small", 1_048_576), ("minimaxai/minimax-m3.1-flash", "MiniMax M3.1 Flash", 262_144),
            ("nvidia/nemotron-3.5-super-vl-120b-a12b", "Nemotron 3.5 Super VL", 1_048_576), ("z-ai/glm-5.3-flash", "GLM 5.3 Flash", 1_000_000)] },
    Provider { id: "zai", name: "Z.ai", cost: "free", card: false,
        limits: "Only its two older Flash models are free. Z.ai limits how many requests run at once.",
        privacy: "Prompts go to Z.ai. Read its privacy policy before you send private code.",
        signup: "https://z.ai/model-api", key_page: "https://z.ai/manage-apikey/apikey-list", hint: "Letters and numbers with a dot in the middle",
        steps: &["Sign up at Z.ai.", "Open the API keys page and create a key.", "Copy the key and paste it here."],
        env: "ZHIPU_API_KEY", npm: COMPATIBLE, api: "https://api.z.ai/api/paas/v4", thinking: true,
        list: "https://api.z.ai/api/paas/v4/models", header: None, check: None, unchecked: false,
        free: Free::Known,
        models: &[("glm-4.7-flash", "GLM 4.7 Flash", 202_752), ("glm-4.5-flash", "GLM 4.5 Flash", 131_072)] },
    Provider { id: "kilo", name: "Kilo Gateway", cost: "free", card: false,
        limits: "Kilo limits how many free requests an account can send. Which models are free changes often.",
        privacy: "The companies behind free models may keep your prompts and train on them.",
        signup: "https://app.kilo.ai/", key_page: "https://app.kilo.ai/profile", hint: "kilo_pat_…",
        steps: &["Sign up at Kilo.", "Open your profile page, then Personal access tokens, and create a token.",
            "Choose how long it works, up to a year. After that you need a new one.", "Copy the token at once, because Kilo shows it only once, and paste it here."],
        env: "KILO_API_KEY", npm: COMPATIBLE, api: "https://api.kilo.ai/api/gateway", thinking: false,
        list: "https://api.kilo.ai/api/gateway/models", header: None, check: Some("https://api.kilo.ai/api/profile"), unchecked: false,
        free: Free::Marked(|m| m["isFree"] == true && text(m, "id").ends_with(":free")),
        models: &[("prime-intellect/intellect-4:free", "INTELLECT-4", 1_048_576), ("particle-ai/particle-1:free", "Particle-1", 1_048_576),
            ("recursive/flint-v1.1:free", "Flint 1.1", 262_144),
            ("nvidia/nemotron-3.5-super-vl:free", "Nemotron 3.5 Super VL", 1_000_000), ("nvidia/nemotron-3-ultra-550b-a55b:free", "Nemotron 3 Ultra", 1_000_000)] },
    Provider { id: "sambanova", name: "SambaNova", cost: "free", card: true,
        limits: "SambaNova answers only after you add a payment method. Then 20 requests a day and 200,000 tokens a day for each model.",
        privacy: "Prompts go to SambaNova. Read its privacy policy before you send private code.",
        signup: "https://cloud.sambanova.ai/", key_page: "https://cloud.sambanova.ai/apis", hint: "Letters, numbers and dashes",
        steps: &["Sign up at SambaNova Cloud.", "Do not add a card, or requests will cost money.", "Open the API keys page and create a key.",
            "Copy the key and paste it here."],
        env: "SAMBANOVA_API_KEY", npm: COMPATIBLE, api: "https://api.sambanova.ai/v1", thinking: false,
        list: "https://api.sambanova.ai/v1/models", header: None, check: None, unchecked: true,
        free: Free::Known,
        models: &[("gemma-4-31B-it", "Gemma 4 31B", 131_072), ("gpt-oss-120b", "GPT OSS 120B", 131_072)] },
    Provider { id: "cohere", name: "Cohere", cost: "trial", card: false,
        limits: "A trial key allows 1,000 requests a month and 20 a minute.",
        privacy: "Prompts go to Cohere. Read its privacy policy before you send private code.",
        signup: "https://dashboard.cohere.com/welcome/register", key_page: "https://dashboard.cohere.com/api-keys", hint: "Letters and numbers",
        steps: &["Sign up at Cohere.", "Open the API keys page and copy the trial key.", "Paste it here."],
        env: "COHERE_API_KEY", npm: COMPATIBLE, api: "https://api.cohere.ai/compatibility/v1", thinking: true,
        list: "https://api.cohere.com/v1/models?page_size=1000", header: None, check: None, unchecked: false,
        free: Free::Known,
        models: &[("north-mini-code-1-0", "North Mini Code", 256_000), ("command-a-plus-05-2026", "Command A Plus", 128_000)] },
    Provider { id: "cerebras", name: "Cerebras", cost: "trial", card: true,
        limits: "$5 of credit for 30 days, then it stops until you buy more. Very fast, with a limit per minute.",
        privacy: "Prompts go to Cerebras. Read its privacy policy before you send private code.",
        signup: "https://cloud.cerebras.ai/", key_page: "https://cloud.cerebras.ai/", hint: "csk-…",
        steps: &["Sign up at Cerebras Cloud.", "Add a card to get the credit. It is not charged unless you buy more.",
            "Open API keys in the menu and create a key.", "Copy the key and paste it here."],
        env: "CEREBRAS_API_KEY", npm: "@ai-sdk/cerebras", api: "https://api.cerebras.ai/v1", thinking: false,
        list: "https://api.cerebras.ai/v1/models", header: None, check: None, unchecked: false,
        free: Free::Known,
        models: &[("inkling-2-small", "Inkling 2 Small", 262_144), ("qwen-3.8-27b", "Qwen 3.8 27B", 131_072), ("gpt-oss-120b", "GPT OSS 120B", 131_072)] },
];

pub fn provider(id: &str) -> Option<&'static Provider> {
    PROVIDERS.iter().find(|p| p.id == id)
}
/// The service of a model id such as `zai/glm-4.7-flash`.
pub fn provider_of(model: &str) -> Option<&'static Provider> {
    provider(model.split_once('/')?.0)
}

impl Provider {
    fn model(&self, id: &str, name: &str, context: u64) -> Value {
        json!({ "id": format!("{}/{id}", self.id), "name": name, "note": self.name, "efforts": [], "context": context })
    }
    /// What to offer when the service's own list is not at hand.
    pub fn known(&self) -> Vec<Value> {
        self.models.iter().map(|(id, name, context)| self.model(id, name, *context)).collect()
    }
    /// The free models that can do a task, out of the service's answer: the known ones first, then the newest.
    pub fn found(&self, answer: &Value) -> Vec<Value> {
        // Google and Cohere write `models` and `name`, the others `data` and `id`.
        let rows = answer["data"].as_array().or(answer["models"].as_array()).map_or(&[][..], Vec::as_slice);
        let id = |row: &Value| {
            let id = if row["id"].is_string() { text(row, "id") } else { text(row, "name") };
            id.strip_prefix("models/").unwrap_or(id).to_string()
        };
        let Free::Marked(free) = self.free else {
            let listed: Vec<Value> = self.models.iter().filter(|(known, ..)| rows.iter().any(|row| id(row) == *known))
                .map(|(id, name, context)| self.model(id, name, *context)).collect();
            // Some lists leave out the free models.
            return if listed.is_empty() { self.known() } else { listed };
        };
        let mut usable: Vec<&Value> = rows.iter().filter(|row| {
            let id = id(row);
            // These choose a model by themselves, or do not say whose it is.
            let router = ["openrouter/", "kilo-auto/", "stealth/"].iter().any(|start| id.starts_with(start));
            free(row) && !router && valid_model_id(&id) && row["context_length"].as_u64().is_some_and(|size| size >= MIN_CONTEXT)
                && row["top_provider"]["max_completion_tokens"].as_u64().is_none_or(|size| size >= OUTPUT)
                && row["supported_parameters"].as_array().is_some_and(|can| can.contains(&json!("tools")))
        }).collect();
        let place = |row: &Value| self.models.iter().position(|(known, ..)| id(row) == *known).unwrap_or(self.models.len());
        usable.sort_by_key(|row| (place(row), std::cmp::Reverse(row["created"].as_u64())));
        usable.into_iter().take(MOST).map(|row| {
            let (id, context) = (id(row), row["context_length"].as_u64().unwrap_or(MIN_CONTEXT));
            let known = self.models.iter().find(|(known, ..)| *known == id).map(|(_, name, _)| *name);
            // "NVIDIA: Nemotron 3 Ultra (free)"
            let full = text(row, "name").trim_end_matches("(free)").trim_end();
            let name = known.unwrap_or_else(|| full.split_once(": ").map_or(full, |(_, name)| name));
            self.model(&id, if name.is_empty() { &id } else { name }, context)
        }).collect()
    }
    /// Tells OpenCode about this service with only the free models. Under a name of its own, because a sign-in stored in OpenCode
    /// for the same service would replace the key, and its catalog would bring in the paid models.
    pub fn keyed(&self, key: String, models: &[Value]) -> Keyed {
        let list: serde_json::Map<String, Value> = models.iter().filter_map(|model| {
            let id = text(model, "id").strip_prefix(self.id)?.strip_prefix('/')?;
            let mut entry = json!({ "name": model["name"], "limit": { "context": model["context"].as_u64().unwrap_or(MIN_CONTEXT), "output": OUTPUT } });
            if self.thinking {
                entry["interleaved"] = json!({ "field": "reasoning_content" });
            }
            Some((id.to_string(), entry))
        }).collect();
        let config = json!({ "name": self.name, "npm": self.npm, "env": [self.env], "options": { "baseURL": self.api }, "models": list });
        Keyed { id: base::extra::free_provider(self.id), env: self.env, key, config: Some(config) }
    }
    /// As the settings page shows it.
    pub fn row(&self, key_saved: bool, models: &[Value]) -> Value {
        let mut out = js::object();
        js::assign(&mut out, json!({ "id": self.id, "name": self.name, "cost": self.cost, "limits": self.limits, "privacy": self.privacy,
            "card": self.card, "signup": self.signup, "keyPage": self.key_page, "steps": self.steps, "hint": self.hint, "keySaved": key_saved,
            "models": models.iter().map(|m| json!({ "id": m["id"], "name": m["name"] })).collect::<Vec<_>>() }));
        out
    }
}

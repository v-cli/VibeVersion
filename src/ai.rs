use serde_json::{json, Value};
use std::path::Path;

fn get_latest_changelog(project_root: &Path) -> Option<String> {
    let path = project_root.join("CHANGELOG.md");
    let content = std::fs::read_to_string(path).ok()?;
    let lines: Vec<&str> = content.lines().collect();
    let mut sections = Vec::new();

    for (i, line) in lines.iter().enumerate() {
        if line.trim().starts_with("## ") {
            sections.push(i);
        }
    }

    if sections.is_empty() {
        return None;
    }

    let start = sections[0];
    let end = if sections.len() > 1 {
        sections[1]
    } else {
        lines.len()
    };

    let block = lines[start..end].join("\n").trim().to_string();
    if block.is_empty() || !block.contains('\n') {
        return None;
    }

    Some(block)
}

pub async fn generate_description(
    project_root: &Path,
    added: &[String],
    modified: &[String],
    deleted: &[String],
) -> Option<String> {
    if added.is_empty() && modified.is_empty() && deleted.is_empty() {
        return Some("No file changes".to_string());
    }

    let mut diff_lines = Vec::new();
    if !added.is_empty() {
        diff_lines.push(format!(
            "Added ({}): {}",
            added.len(),
            added.iter().take(8).cloned().collect::<Vec<_>>().join(", ")
        ));
    }
    if !modified.is_empty() {
        diff_lines.push(format!(
            "Modified ({}): {}",
            modified.len(),
            modified
                .iter()
                .take(8)
                .cloned()
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    if !deleted.is_empty() {
        diff_lines.push(format!(
            "Deleted ({}): {}",
            deleted.len(),
            deleted
                .iter()
                .take(8)
                .cloned()
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    let diff_prompt = diff_lines.join("\n");
    let changelog = get_latest_changelog(project_root);

    let prompt = if let Some(log) = changelog {
        format!("You are writing a short release description for a code snapshot.\n\nLatest CHANGELOG section:\n{}\n\nDiff summary:\n{}\n\nRules:\n1. Prioritize the CHANGELOG intent. Use diff only as a consistency check.\n2. Write 1-2 concise sentences (max 3 sentences).\n3. Focus on user-facing purpose or functional impact, not file-level implementation details.\n4. Output plain text only, no prefix or quotes.", log, diff_prompt)
    } else {
        format!("The following is a code project diff summary:\n\n{}\n\nWrite a concise release description in 1-2 sentences (max 3 sentences).\nFocus on high-level purpose or functional impact, avoid file-level technical details.\nOutput plain text only.", diff_prompt)
    };

    // Load AI settings from vc's profile system
    #[derive(serde::Deserialize)]
    struct VcGlobal {
        #[serde(default)]
        ai_profiles: Vec<VcProfile>,
    }

    #[derive(serde::Deserialize)]
    struct VcProfile {
        id: String,
        provider: String,
        model: String,
        base_url: String,
        api_key: String,
    }

    #[derive(serde::Deserialize, Default)]
    struct VvProject {
        #[serde(default)]
        active_profile_id: String,
    }

    let vc_manager = vibe_core::config::ConfigManager::new("vc");
    let vc_global_path = vc_manager.global_config_path()?;
    let vc_global: VcGlobal = vibe_core::config::ConfigManager::load_toml(&vc_global_path).ok()?;

    if vc_global.ai_profiles.is_empty() {
        return None;
    }

    // Get active profile from vv's project config
    let vv_manager = vibe_core::config::ConfigManager::new("vv");
    let vv_project_path = vv_manager.project_config_path(project_root);
    let vv_project: VvProject = if vv_project_path.exists() {
        vibe_core::config::ConfigManager::load_toml(&vv_project_path).unwrap_or_default()
    } else {
        VvProject::default()
    };

    let profile = if !vv_project.active_profile_id.is_empty() {
        vc_global
            .ai_profiles
            .iter()
            .find(|p| p.id == vv_project.active_profile_id)
            .or_else(|| vc_global.ai_profiles.first())
    } else {
        vc_global.ai_profiles.first()
    }?;

    let api_key = if !profile.api_key.is_empty() {
        profile.api_key.clone()
    } else {
        // Fallback to environment variable
        let defaults =
            vibe_core::config::provider::ProviderDefaults::for_provider(&profile.provider);
        std::env::var(&defaults.api_key_env).ok()?
    };

    let client = reqwest::Client::new();

    // Determine API format from provider
    let api_format =
        vibe_core::config::provider::ProviderDefaults::for_provider(&profile.provider).api_format;

    match api_format {
        vibe_core::config::provider::ApiFormat::OpenAiChat
        | vibe_core::config::provider::ApiFormat::OpenAiResponses => {
            let url = if profile.base_url.ends_with("/v1") {
                format!("{}/chat/completions", profile.base_url)
            } else {
                format!("{}/v1/chat/completions", profile.base_url)
            };

            let body = json!({
                "model": profile.model,
                "messages": [
                    {"role": "user", "content": prompt}
                ],
                "max_tokens": 100,
            });

            if let Ok(resp) = client
                .post(&url)
                .bearer_auth(&api_key)
                .json(&body)
                .send()
                .await
            {
                if let Ok(json) = resp.json::<Value>().await {
                    if let Some(content) = json["choices"][0]["message"]["content"].as_str() {
                        return Some(content.trim().to_string());
                    }
                }
            }
        }
        vibe_core::config::provider::ApiFormat::Anthropic => {
            let url = format!("{}/v1/messages", profile.base_url);
            let body = json!({
                "model": profile.model,
                "messages": [
                    {"role": "user", "content": prompt}
                ],
                "max_tokens": 100,
            });

            if let Ok(resp) = client
                .post(&url)
                .header("x-api-key", &api_key)
                .header("anthropic-version", "2023-06-01")
                .json(&body)
                .send()
                .await
            {
                if let Ok(json) = resp.json::<Value>().await {
                    if let Some(content) = json["content"][0]["text"].as_str() {
                        return Some(content.trim().to_string());
                    }
                }
            }
        }
        vibe_core::config::provider::ApiFormat::Gemini => {
            let url = format!(
                "{}/{}:generateContent?key={}",
                profile.base_url, profile.model, api_key
            );
            let body = json!({
                "contents": [{"role": "user", "parts": [{"text": prompt}]}],
                "generationConfig": {"maxOutputTokens": 100},
            });

            if let Ok(resp) = client.post(&url).json(&body).send().await {
                if let Ok(json) = resp.json::<Value>().await {
                    if let Some(content) =
                        json["candidates"][0]["content"]["parts"][0]["text"].as_str()
                    {
                        return Some(content.trim().to_string());
                    }
                }
            }
        }
    }

    None
}

/// Ask AI a question with system context (for `vv ask` command).
pub async fn ask_ai(
    question: &str,
    system_prompt: &str,
    ai_settings: &vibe_core::config::provider::AiSettings,
) -> Option<String> {
    let api_key = ai_settings.api_key.as_ref()?;
    let client = reqwest::Client::new();

    match ai_settings.api_format {
        vibe_core::config::provider::ApiFormat::OpenAiChat
        | vibe_core::config::provider::ApiFormat::OpenAiResponses => {
            let url = if ai_settings.api_base.ends_with("/v1") {
                format!("{}/chat/completions", ai_settings.api_base)
            } else {
                format!("{}/v1/chat/completions", ai_settings.api_base)
            };
            let body = json!({
                "model": ai_settings.model,
                "messages": [
                    {"role": "system", "content": system_prompt},
                    {"role": "user", "content": question}
                ],
                "max_tokens": 800,
            });
            if let Ok(resp) = client
                .post(&url)
                .bearer_auth(api_key)
                .json(&body)
                .send()
                .await
            {
                if let Ok(json) = resp.json::<Value>().await {
                    if let Some(content) = json["choices"][0]["message"]["content"].as_str() {
                        return Some(content.trim().to_string());
                    }
                }
            }
        }
        vibe_core::config::provider::ApiFormat::Anthropic => {
            let url = format!("{}/v1/messages", ai_settings.api_base);
            let body = json!({
                "model": ai_settings.model,
                "system": system_prompt,
                "messages": [{"role": "user", "content": question}],
                "max_tokens": 800,
            });
            if let Ok(resp) = client
                .post(&url)
                .header("x-api-key", api_key)
                .header("anthropic-version", "2023-06-01")
                .json(&body)
                .send()
                .await
            {
                if let Ok(json) = resp.json::<Value>().await {
                    if let Some(content) = json["content"][0]["text"].as_str() {
                        return Some(content.trim().to_string());
                    }
                }
            }
        }
        vibe_core::config::provider::ApiFormat::Gemini => {
            let url = format!(
                "{}/{}:generateContent?key={}",
                ai_settings.api_base, ai_settings.model, api_key
            );
            let body = json!({
                "contents": [{"role": "user", "parts": [{"text": format!("{}\n\n{}", system_prompt, question)}]}],
                "generationConfig": {"maxOutputTokens": 800},
            });
            if let Ok(resp) = client.post(&url).json(&body).send().await {
                if let Ok(json) = resp.json::<Value>().await {
                    if let Some(content) =
                        json["candidates"][0]["content"]["parts"][0]["text"].as_str()
                    {
                        return Some(content.trim().to_string());
                    }
                }
            }
        }
    }
    None
}

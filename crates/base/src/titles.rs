use crate::{js::{self, matches, replace, replace_all, test, text}, re};
use serde_json::{Value, json};

/// Use the agent already doing the work. Gemini supplies its own session title.
pub const ASK_FOR_TITLE: &str = "\n\nFirst line: \"Tesseract title: \" + 3–8 words naming the task in the user’s language (<80 characters, no private details). Repeat only for changed goals. Skip for exact formats.";

pub fn set_title(job: &mut Value, value: &str) {
    if text(job, "source") != "app" || js::truthy(&job["subagent"]) {
        return;
    }
    let title = replace_all(re!(r"\s+"), value.trim(), " ");
    if !title.is_empty() && js::len(&title) <= 80 && !test(re!(r"[\x00-\x1f\x7f\x{202a}-\x{202e}\x{2066}-\x{2069}]"), &title) {
        job["title"] = json!(title);
    }
}

// A title may arrive on its own before a tool call, or above the answer.
const PREFIX: &str = "Tesseract title:";
pub fn answer_text(job: &mut Value, answer: &str, partial: bool) -> String {
    if answer.is_empty() || text(job, "source") != "app" || js::truthy(&job["subagent"]) || text(job, "agent") == "gemini" {
        return answer.into();
    }
    if partial && PREFIX.starts_with(answer) {
        return String::new();
    }
    let Some(rest) = answer.strip_prefix(PREFIX) else { return answer.into() };
    match rest.split_once('\n') {
        None if partial => String::new(),
        None => {
            set_title(job, rest);
            String::new()
        }
        Some((title, body)) => {
            set_title(job, title);
            replace(re!(r"^(?:[ \t]*\r?\n)+"), body, "")
        }
    }
}

/// Older chats have no title metadata. Prefer a short description of the
/// completed change to an opening request that was cut off mid-sentence.
pub fn previous_title(job: &Value) -> Option<String> {
    let steps = job["steps"].as_array()?;
    for (i, step) in steps.iter().enumerate().rev() {
        if steps.get(i + 1).is_some_and(|next| text(next, "text") != "You replied") {
            continue;
        }
        let Some(detail) = step["detail"].as_str() else { continue };
        if text(step, "kind") != "say" || text(step, "text") == "You replied" {
            continue;
        }
        let line = replace(re!(r"(?i)^(?:fixed|done|implemented)[.!]\s+"), detail, "");
        let line = line.split('\n').next().unwrap_or("").trim_end_matches('\r');
        if let Some(heading) = matches(re!(r"^#{1,3} (.{8,72})$"), line) {
            return heading[1].clone();
        }
        let plain = line.replace("**", "").replace('`', "");
        let end = re!(r"[,!]|\.(?:\s|$)").find(&plain).ok().flatten().map_or(plain.len(), |m| m.start());
        let sentence = &plain[..end];
        if test(re!(r"(?i)^(I|we|you|it|this|that)\b"), sentence) {
            continue;
        }
        if test(re!(r"(?i) now "), sentence) {
            let title = replace(re!(r"(?i) now "), sentence, " ");
            let title = replace(re!(r"(?i) (?:at the (?:top|bottom)|instead of|rather than) .+$"), &title, "");
            if js::len(&title) <= 80 {
                return Some(title);
            }
        }
    }
    None
}

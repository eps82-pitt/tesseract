use crate::{js::test, re};

const ORDER: [&str; 9] = ["none", "minimal", "low", "medium", "high", "xhigh", "max", "ultra", "persistent"];
/// Low to high. Unknown levels go last.
pub fn sort_efforts(mut levels: Vec<String>) -> Vec<String> {
    levels.sort_by_key(|level| ORDER.iter().position(|o| o == level).unwrap_or(ORDER.len()));
    levels
}

/// Only use effort levels the selected model advertises. The user's explicit
/// choice for the lead always wins. A helper's effort was chosen by an agent.
pub fn saved_effort(levels: &[String], requested: &str, helper: bool, read_only: bool) -> String {
    if !requested.is_empty() && (!helper || ["none", "minimal", "low", "medium"].contains(&requested)) {
        return requested.into();
    }
    let preferred = if helper && read_only && requested.is_empty() { ["low", "medium"] } else { ["medium", "low"] };
    preferred.into_iter().find(|p| levels.iter().any(|l| l == p)).unwrap_or(requested).into()
}

/// Auto: picks low, medium or high from the request itself, right away and without asking a model.
/// Higher levels cost far more, so only the user chooses them. A reply can raise the effort of a task, never lower it.
pub fn auto_effort(levels: &[String], text: &str, current: &str) -> String {
    let hard = [
        re!(r"(?i)\b(debug|investigat|diagnos|root cause|why (is|does|do|are|did)|figure out|intermittent|flaky|race condition|deadlock|memory leak)"),
        re!(r"(?i)\b(architect|redesign|refactor|rewrite|migrat|restructur|overhaul|from scratch|integrat|algorithm|optimi[sz]|performance|concurren)"),
        re!(r"(?i)\b(security|vulnerab|encrypt|authenticat|audit|payment|data loss|prove|derive)"),
        re!(r"(?i)\b((entire|whole|every|all( of)? the) (app|project|codebase|repo|repository|site|code|files|pages)|end.to.end|significantly|thorough|in depth|production)"),
    ];
    let easy = re!(r"(?i)^\W*(please |can you |could you |just )*(fix (a |the |this )?typo|rename|reword|bump|commit|push|pull|run|open|list|show|print|translate|format|delete|remove|add a comment|what('s| is| are)|which|where|who|when|how many|change the (colou?r|text|title|label|name|word|icon|font))\b");
    let words = text.split_whitespace().count().max(1);
    let parts = re!(r"(?m)^\s*([-*•]|\d+[.)])\s").find_iter(text).count()
        + re!(r"(?i)\b(also|and then|as well as|additionally|after that|once you)\b").find_iter(text).count();
    let signs = hard.iter().filter(|sign| test(sign, text)).count();
    let score = signs + (words > 60) as usize + (words > 200) as usize + (parts > 1) as usize + (parts > 4) as usize;
    let wanted = if score > 1 { 2 } else if score == 0 && words <= 25 && test(easy, text) { 0 } else { 1 };
    let least = ["low", "medium", "high"].iter().position(|l| *l == current).map_or(wanted, |c| wanted.max(c));
    let near = [["low", "medium", "high"], ["medium", "low", "high"], ["high", "medium", "low"]][least];
    near.into_iter().find(|n| levels.iter().any(|l| l == n)).unwrap_or("").into()
}

pub const SAVE_CONTEXT: &str = "\n\nConserve usage. Search first, read only relevant ranges, and filter verbose logs. Reuse findings. After repeated errors, change approach. Keep updates and answers concise unless asked for detail.";
pub const HELPER_CONTEXT: &str = "\n\nReport only actionable findings, changes, evidence and blockers. Avoid copying logs or repeating the assignment.";

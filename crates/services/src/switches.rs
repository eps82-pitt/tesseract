//! What is on or off in Tesseract only: `{skills: {name}, plugins: {agent: {id}}}`. What is not here is as it is outside Tesseract.
use base::{Value, json, store::{read_json, write_atomic}};
use sha2::{Digest, Sha256};
use std::{path::{Path, PathBuf}, sync::Mutex};

static SAVING: Mutex<()> = Mutex::new(());

pub fn read(data: &Path) -> Value {
    read_json(&data.join("switches.json")).filter(Value::is_object).unwrap_or_else(|| json!({}))
}
/// `None` forgets the switch.
pub fn set(data: &Path, path: &[&str], on: Option<bool>) -> Result<(), String> {
    let _one = SAVING.lock().unwrap_or_else(|e| e.into_inner());
    let file = data.join("switches.json");
    // One that cannot be read now is not replaced: that would lose every other switch.
    let mut all = match read_json(&file).filter(Value::is_object) {
        Some(all) => all,
        None if matches!(file.try_exists(), Ok(false)) => json!({}),
        None => return Err("Could not read the saved switches, so nothing was changed.".into()),
    };
    let mut at = &mut all;
    for key in path {
        if !at.is_object() {
            *at = json!({});
        }
        at = &mut at[*key];
    }
    *at = json!(on);
    write_atomic(&file, all.to_string().as_bytes()).map_err(|_| "Could not save the switch.".into())
}
/// Settings for one start of Claude. Named by what is in it, so a task that starts meanwhile never reads another project's file.
pub fn settings_file(data: &Path, settings: &Value) -> std::io::Result<PathBuf> {
    let said = settings.to_string();
    let file = data.join("claude-settings").join(format!("{:.16}.json", format!("{:x}", Sha256::digest(&said))));
    if !file.exists() {
        write_atomic(&file, said.as_bytes())?;
    }
    Ok(file)
}

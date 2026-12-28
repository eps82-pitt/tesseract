use super::*;
use base::store::{read_json, write_json};

impl Engine {
    fn note_file(&self, project: &str) -> Result<PathBuf, Value> {
        if !self.config.has_project(project) { return Err(fail(CHOOSE_PROJECT)) }
        let dir = self.data.join("notes");
        if std::fs::create_dir_all(&dir).is_err() || !base::files::is_real_dir(&dir) {
            return Err(fail("Could not open project notes."));
        }
        // Check the project inside the file as well, so collisions never share notes.
        // FNV-1a, because Rust's own hash may change between versions.
        let hash = project.bytes().fold(0xcbf29ce484222325u64, |hash, byte| (hash ^ byte as u64).wrapping_mul(0x100000001b3));
        Ok(dir.join(format!("{hash:016x}.json")))
    }
    pub(super) fn notes(&self, project: &str) -> Value {
        let path = match self.note_file(project) { Ok(p) => p, Err(e) => return e };
        if matches!(path.try_exists(), Ok(false)) { return json!({"ok":true,"text":"","suggested":[]}) }
        if base::files::is_real_file(&path) && let Some(mut data) = read_json(&path)
            && data["project"] == project && data["text"].is_string() && data["suggested"].is_array() {
            delete(&mut data, "project");
            return data
        }
        fail("Could not read project notes.")
    }
    fn write_notes(&self, project: &str, mut data: Value) -> Value {
        let path = match self.note_file(project) { Ok(p) => p, Err(e) => return e };
        data["project"] = json!(project);
        if write_json(&path, &data).is_err() { return fail("Could not save project notes.") }
        delete(&mut data, "project");
        data
    }
    pub(super) fn suggest(&self, project: &str, args: &Value) -> Value {
        let note = text(args, "text").trim();
        if !is_message(&args["text"]) || js::len(note) > 300 { return fail("Suggest up to 300 characters.") }
        let mut data = self.notes(project);
        if !is_ok(&data) { return data }
        let list = data["suggested"].as_array_mut().unwrap();
        if !list.iter().any(|v| v == note) {
            if list.len() >= 100 { return fail("Review the pending notes first.") }
            list.push(json!(note));
            let saved = self.write_notes(project, data);
            if !is_ok(&saved) { return saved }
        }
        json!({"ok":true,"result":"Waiting for user approval."})
    }
    pub(super) fn save_notes(&self, input: &Value) -> Value {
        let project = text(input, "project");
        let mut data = self.notes(project);
        if !is_ok(&data) { return data }
        let Some(body) = input["text"].as_str() else { return fail("Provide the project notes as text.") };
        let mut body = body.to_string();
        for key in ["accept", "dismiss"] {
            if let Some(note) = input.get(key) {
                let list = data["suggested"].as_array_mut().unwrap();
                let Some(index) = list.iter().position(|v| v == note) else { return fail("This suggestion is no longer available.") };
                list.remove(index);
                if key == "accept" {
                    if !body.is_empty() { body.push('\n'); }
                    body.push_str(js::string(note));
                }
            }
        }
        if body.contains('\0') || js::len(&body) > 8000 { return fail("Keep project notes under 8,001 characters.") }
        data["text"] = json!(body);
        self.write_notes(project, data)
    }
    pub(super) fn with_notes(&self, project: &str, prompt: String) -> String {
        let data = self.notes(project);
        let notes = text(&data, "text").trim();
        if notes.is_empty() { prompt } else { format!("Project notes:\n{notes}\n\n{prompt}") }
    }
}

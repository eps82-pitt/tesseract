//! Environment variables. Windows ignores the case of their names, and so does this.
use crate::{js::test, re};
use indexmap::IndexMap;

#[derive(Clone, Default, Debug)]
pub struct Env(IndexMap<String, String>);

impl Env {
    pub fn current() -> Self {
        std::env::vars_os().filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?))).collect()
    }
    fn index(&self, key: &str) -> Option<usize> {
        if cfg!(windows) { self.0.keys().position(|k| k.eq_ignore_ascii_case(key)) } else { self.0.get_index_of(key) }
    }
    /// The value, or None when it is missing or empty.
    pub fn get(&self, key: &str) -> Option<&str> {
        self.0.get_index(self.index(key)?).map(|(_, v)| v.as_str()).filter(|v| !v.is_empty())
    }
    pub fn set(&mut self, key: impl Into<String>, value: impl Into<String>) {
        let key = key.into();
        match self.index(&key) {
            Some(at) => self.0[at] = value.into(),
            None => {
                self.0.insert(key, value.into());
            }
        }
    }
    pub fn remove(&mut self, key: &str) {
        if let Some(at) = self.index(key) {
            self.0.shift_remove_index(at);
        }
    }
    pub fn retain(&mut self, mut keep: impl FnMut(&str) -> bool) {
        self.0.retain(|k, _| keep(k));
    }
    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.0.iter().map(|(k, v)| (k.as_str(), v.as_str()))
    }
    /// `{...this, ...other}`.
    pub fn with(&self, other: &Env) -> Env {
        let mut next = self.clone();
        for (k, v) in other.iter() {
            next.set(k, v);
        }
        next
    }
    /// Without the variables that would tie a child to the Claude session around it.
    pub fn clean(&self) -> Env {
        let mut next = self.clone();
        next.retain(|key| !test(re!(r"(?i)^(CLAUDECODE|CLAUDE_CODE_)"), key));
        next
    }
}
impl<K: Into<String>, V: Into<String>> FromIterator<(K, V)> for Env {
    fn from_iter<T: IntoIterator<Item = (K, V)>>(items: T) -> Self {
        let mut env = Env::default();
        for (k, v) in items {
            env.set(k, v);
        }
        env
    }
}

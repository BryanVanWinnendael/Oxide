//! `{{name}}` references in a field: where they are, whether they resolve,
//! and the one being typed at the caret. Offsets are in chars.

use super::model::*;
use std::collections::HashMap;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct VariableToken {
    pub start: usize,
    pub end: usize,
    pub name: String,
    pub known: bool,
    pub value: String,
    pub secret: bool,
}

impl Workspace {
    /// Values of the active environment's variables, and which are secret.
    pub fn active_var_info(&self) -> (Vars, HashMap<String, bool>) {
        let mut values = Vars::new();
        let mut secrets = HashMap::new();
        if let Some(e) = self.environment(&self.active_env) {
            for v in e.vars.iter().filter(|v| v.enabled && !v.key.is_empty()) {
                values.insert(v.key.clone(), v.value.clone());
                secrets.insert(v.key.clone(), v.secret);
            }
        }
        (values, secrets)
    }

    /// The names to complete while a `{{` is typed, sorted.
    pub fn variable_names(&self) -> Vec<String> {
        let mut out: Vec<String> = self.active_vars().into_keys().collect();
        out.sort();
        out
    }
}

/// Finds `{{name}}` and `{{ name }}`. An unclosed `{{` is left as typed.
pub fn variable_tokens(s: &str, values: &Vars, secrets: &HashMap<String, bool>) -> Vec<VariableToken> {
    let r: Vec<char> = s.chars().collect();
    let mut out = vec![];
    let mut i = 0;
    while i < r.len() {
        if r[i] != '{' || i + 1 >= r.len() || r[i + 1] != '{' {
            i += 1;
            continue;
        }
        let mut end = i + 2;
        while end < r.len() && r[end] != '}' {
            end += 1;
        }
        if end + 1 >= r.len() || r[end + 1] != '}' {
            i += 2;
            continue;
        }
        let name: String = r[i + 2..end].iter().collect::<String>().trim().to_string();
        if !name.is_empty() {
            let value = values.get(&name);
            out.push(VariableToken {
                start: i,
                end: end + 2,
                known: value.is_some(),
                value: value.cloned().unwrap_or_default(),
                secret: secrets.get(&name).copied().unwrap_or(false),
                name,
            });
        }
        i = end + 2;
    }
    out
}

/// The `{{...}}` being typed at `caret`: (start, end, query). The range is
/// what accepting a completion replaces, past a `}}` already typed. A closed
/// reference before the caret is not a query.
pub fn variable_query(text: &str, caret: usize) -> Option<(usize, usize, String)> {
    let r: Vec<char> = text.chars().collect();
    if caret > r.len() || caret < 2 {
        return None;
    }
    let open = (0..=caret - 2).rev().find(|&i| r[i] == '{' && r[i + 1] == '{')?;
    if (open + 2..caret).any(|i| r[i] == '}' && i + 1 < r.len() && r[i + 1] == '}') {
        return None;
    }
    let end = if caret + 1 < r.len() && r[caret] == '}' && r[caret + 1] == '}' { caret + 2 } else { caret };
    let query: String = r[open + 2..caret].iter().collect();
    Some((open, end, query.trim().to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_find_every_reference() {
        let values: Vars = [("baseUrl", "https://api.test"), ("id", "42")].map(|(k, v)| (k.to_string(), v.to_string())).into();
        let secrets: HashMap<String, bool> = [("id".to_string(), true)].into();
        let toks = variable_tokens("{{baseUrl}}/users/{{ id }}/{{missing}} and {{unclosed", &values, &secrets);
        let got: Vec<_> = toks.iter().map(|t| (t.name.as_str(), t.start, t.end, t.known, t.secret)).collect();
        assert_eq!(got, [("baseUrl", 0, 11, true, false), ("id", 18, 26, true, true), ("missing", 27, 38, false, false)]);
        assert_eq!(toks[0].value, "https://api.test");

        let toks = variable_tokens("{{baseUrl}}/{{nope}}", &values, &HashMap::new());
        assert_eq!((toks[1].start, toks[1].end, toks[1].known), (12, 20, false));
    }

    #[test]
    fn query_finds_the_reference_being_typed() {
        assert_eq!(variable_query("{{base}}", 8), None);
        assert_eq!(variable_query("{{base", 6), Some((0, 6, "base".into())));
        assert_eq!(variable_query("x {{ base ", 10), Some((2, 10, "base".into())));
        // A closing brace already typed is part of what a completion replaces.
        assert_eq!(variable_query("{{base}}", 6), Some((0, 8, "base".into())));
        assert_eq!(variable_query("{{", 2), Some((0, 2, String::new())));
        assert_eq!(variable_query("ab", 9), None);
    }

    #[test]
    fn workspace_var_info() {
        let d = default_data();
        let w = d.ws().unwrap();
        let (values, secrets) = w.active_var_info();
        assert_eq!(values["baseUrl"], "https://httpbin.org");
        assert!(!secrets.contains_key("token"), "disabled variable listed");
        assert_eq!(w.variable_names(), ["baseUrl"]);
    }
}

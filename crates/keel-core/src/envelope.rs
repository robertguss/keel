use serde_json::{Map, Value};

pub const EXIT_OK: i32 = 0;
pub const EXIT_CHECK_FAILED: i32 = 1;
pub const EXIT_ERROR: i32 = 2;

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct AgentEnvelope<T> {
    pub tool: String,
    pub command: String,
    pub ok: bool,
    pub exit_code: i32,
    pub data: T,
    pub warnings: Vec<String>,
    pub truncated: bool,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ErrorEnvelope {
    pub code: String,
    pub message: String,
    pub counts: Option<serde_json::Value>,
    pub samples: Vec<serde_json::Value>,
    pub fix_hint: String,
    pub retryable: bool,
}

pub fn project_json(
    value: serde_json::Value,
    fields: &[String],
    max_tokens: Option<usize>,
) -> (serde_json::Value, bool) {
    let projected = if fields.is_empty() {
        value
    } else {
        project_selected_fields(&value, fields)
    };

    let Some(budget) = max_tokens else {
        return (projected, false);
    };
    if estimated_tokens(&projected) <= budget {
        return (projected, false);
    }

    let mut shrunk = projected;
    for _ in 0..10_000 {
        if estimated_tokens(&shrunk) <= budget {
            return (shrunk, true);
        }
        let mut candidates = Vec::new();
        collect_shrink_candidates(&shrunk, Vec::new(), &mut candidates);
        candidates.sort_by(|left, right| right.0.cmp(&left.0).then_with(|| left.1.cmp(&right.1)));
        let Some((_, path)) = candidates.into_iter().next() else {
            break;
        };
        shrink_value_at_path(&mut shrunk, &path);
    }

    if estimated_tokens(&shrunk) <= budget {
        (shrunk, true)
    } else {
        let mut object = Map::new();
        object.insert("_truncated".to_string(), Value::Bool(true));
        (Value::Object(object), true)
    }
}

fn project_selected_fields(value: &Value, fields: &[String]) -> Value {
    match value {
        Value::Array(items) => Value::Array(
            items
                .iter()
                .map(|item| {
                    if item.is_object() {
                        project_object_fields(item, fields)
                    } else {
                        item.clone()
                    }
                })
                .collect(),
        ),
        Value::Object(_) => project_object_fields(value, fields),
        scalar => scalar.clone(),
    }
}

fn project_object_fields(value: &Value, fields: &[String]) -> Value {
    let mut output = Map::new();
    for field in fields {
        let parts: Vec<&str> = field.split('.').filter(|part| !part.is_empty()).collect();
        insert_selected_path(&mut output, value, &parts);
    }
    Value::Object(output)
}

fn insert_selected_path(output: &mut Map<String, Value>, source: &Value, parts: &[&str]) {
    let Some((key, rest)) = parts.split_first() else {
        return;
    };
    let Some(selected) = source.get(*key) else {
        return;
    };
    if rest.is_empty() {
        output.insert((*key).to_string(), selected.clone());
        return;
    }
    if !selected.is_object() {
        return;
    }
    let entry = output
        .entry((*key).to_string())
        .or_insert_with(|| Value::Object(Map::new()));
    if !entry.is_object() {
        *entry = Value::Object(Map::new());
    }
    if let Value::Object(child) = entry {
        insert_selected_path(child, selected, rest);
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum ValuePathSegment {
    Key(String),
    Index(usize),
}

fn collect_shrink_candidates(
    value: &Value,
    path: Vec<ValuePathSegment>,
    candidates: &mut Vec<(usize, Vec<ValuePathSegment>)>,
) {
    match value {
        Value::Array(items) => {
            if !items.is_empty() {
                candidates.push((items.len(), path.clone()));
            }
            for (index, item) in items.iter().enumerate() {
                let mut child_path = path.clone();
                child_path.push(ValuePathSegment::Index(index));
                collect_shrink_candidates(item, child_path, candidates);
            }
        }
        Value::Object(object) => {
            for (key, item) in object {
                let mut child_path = path.clone();
                child_path.push(ValuePathSegment::Key(key.clone()));
                collect_shrink_candidates(item, child_path, candidates);
            }
        }
        Value::String(text) if !text.is_empty() => {
            candidates.push((text.len(), path));
        }
        _ => {}
    }
}

fn shrink_value_at_path(value: &mut Value, path: &[ValuePathSegment]) {
    let Some(target) = value_at_path_mut(value, path) else {
        return;
    };
    match target {
        Value::Array(items) => {
            let new_len = items.len() / 2;
            items.truncate(new_len);
        }
        Value::String(text) => {
            let mut new_len = text.len() / 2;
            while !text.is_char_boundary(new_len) {
                new_len = new_len.saturating_sub(1);
            }
            text.truncate(new_len);
        }
        _ => {}
    }
}

fn value_at_path_mut<'a>(value: &'a mut Value, path: &[ValuePathSegment]) -> Option<&'a mut Value> {
    let Some((segment, rest)) = path.split_first() else {
        return Some(value);
    };
    match segment {
        ValuePathSegment::Key(key) => {
            if let Value::Object(object) = value {
                object
                    .get_mut(key)
                    .and_then(|child| value_at_path_mut(child, rest))
            } else {
                None
            }
        }
        ValuePathSegment::Index(index) => {
            if let Value::Array(items) = value {
                items
                    .get_mut(*index)
                    .and_then(|child| value_at_path_mut(child, rest))
            } else {
                None
            }
        }
    }
}

fn estimated_tokens(value: &Value) -> usize {
    serde_json::to_string(value)
        .map(|serialized| serialized.len().div_ceil(4))
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::project_json;
    use serde_json::json;

    #[test]
    fn projects_top_level_and_nested_fields() {
        let input = json!({
            "a": 1,
            "b": 2,
            "meta": {"version": 3, "ignored": true}
        });
        let (projected, truncated) =
            project_json(input, &["a".to_string(), "meta.version".to_string()], None);
        assert_eq!(projected, json!({"a": 1, "meta": {"version": 3}}));
        assert!(!truncated);
    }

    #[test]
    fn projects_fields_inside_top_level_arrays() {
        let input = json!([
            {"id": 1, "secret": "x", "meta": {"keep": true, "drop": false}},
            {"id": 2, "secret": "y", "meta": {"keep": false, "drop": true}}
        ]);
        let (projected, _) =
            project_json(input, &["id".to_string(), "meta.keep".to_string()], None);
        assert_eq!(
            projected,
            json!([
                {"id": 1, "meta": {"keep": true}},
                {"id": 2, "meta": {"keep": false}}
            ])
        );
    }

    #[test]
    fn max_tokens_shrinks_arrays_and_strings_to_valid_json() {
        let input = json!({
            "rows": [1, 2, 3, 4, 5, 6, 7, 8],
            "message": "abcdefghijklmnopqrstuvwxyzabcdefghijklmnopqrstuvwxyz"
        });
        let (projected, truncated) = project_json(input, &[], Some(12));
        assert!(truncated);
        assert!(projected.is_object());
        assert!(serde_json::to_string(&projected).is_ok());
        assert!(
            serde_json::to_string(&projected)
                .map(|text| text.len().div_ceil(4))
                .unwrap_or(usize::MAX)
                <= 12
                || projected.get("_truncated") == Some(&serde_json::Value::Bool(true))
        );
    }

    #[test]
    fn tiny_budget_falls_back_to_valid_truncation_marker() {
        let input = json!({"rows": [1, 2, 3], "message": "long"});
        let (projected, truncated) = project_json(input, &[], Some(0));
        assert!(truncated);
        assert_eq!(projected, json!({"_truncated": true}));
        assert!(serde_json::to_string(&projected).is_ok());
    }
}

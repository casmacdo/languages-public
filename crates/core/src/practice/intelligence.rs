//! Allowlist-only, text-free learning observations. Counters are client
//! observations, not authoritative grades or proof of attention.
use serde_json::{json, Value};

pub const MAX_ACTIVE_MS: u64 = 3_600_000;

pub fn valid_observation_id(id: &str) -> bool {
    id.len() == 32
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn short_id(value: &Value) -> Option<&str> {
    value.as_str().filter(|s| {
        s.len() <= 96
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_-.:".contains(&b))
    })
}

fn number(obj: &serde_json::Map<String, Value>, key: &str, max: u64) -> Option<Option<u64>> {
    match obj.get(key) {
        None => Some(None),
        Some(v) => Some(Some(v.as_u64().filter(|n| *n <= max)?)),
    }
}

/// Reject unknown fields and free text at the boundary. Only bounded numbers,
/// opaque identifiers and closed labels survive; keep timings out of FSRS.
pub fn parse_observation(raw: &str) -> Option<Value> {
    if raw.len() > 2048 {
        return None;
    }
    let body: Value = serde_json::from_str(raw).ok()?;
    let obj = body.as_object()?;
    let id = obj.get("id")?.as_str()?;
    if !valid_observation_id(id) {
        return None;
    }
    let kind = match obj.get("kind")?.as_str()? {
        "exercise" => "exercise",
        "decision" => "decision",
        _ => return None,
    };
    let allowed: &[&str] = if kind == "decision" {
        &[
            "id",
            "revision",
            "kind",
            "status",
            "skill_id",
            "choice",
            "active_ms",
        ]
    } else {
        &[
            "id",
            "revision",
            "kind",
            "status",
            "skill_id",
            "exercise_id",
            "active_ms",
            "feedback_ms",
            "hint_ms",
            "revisions",
            "replays",
            "cue_arm",
        ]
    };
    if obj.keys().any(|k| !allowed.contains(&k.as_str())) {
        return None;
    }
    let revision = obj
        .get("revision")?
        .as_u64()
        .filter(|n| (1..=1000).contains(n))?;
    let active = number(obj, "active_ms", MAX_ACTIVE_MS)?.unwrap_or(0);
    let feedback = number(obj, "feedback_ms", MAX_ACTIVE_MS)?.unwrap_or(0);
    let hint = number(obj, "hint_ms", MAX_ACTIVE_MS)?.unwrap_or(0);
    if feedback > active || hint > active || (feedback > 0 && hint > feedback) {
        return None;
    }
    let revisions = number(obj, "revisions", 500)?.unwrap_or(0);
    let replays = number(obj, "replays", 100)?.unwrap_or(0);
    let status = match obj.get("status").and_then(Value::as_str) {
        Some("open" | "selected" | "checked" | "abandoned" | "completed") => {
            obj.get("status").and_then(Value::as_str)
        }
        None => None,
        _ => return None,
    };
    if kind == "exercise" && status.is_none() {
        return None;
    }
    let choice = match obj.get("choice").and_then(Value::as_str) {
        Some(c @ ("resume" | "warmup" | "practice" | "word" | "listening" | "recall" | "stop")) => {
            Some(c)
        }
        None => None,
        _ => return None,
    };
    if kind == "decision" && choice.is_none() {
        return None;
    }
    let mut clean = json!({
        "id": id, "revision": revision, "kind": kind,
        "active_ms": active, "revisions": revisions, "replays": replays
    });
    if let Some(status) = status {
        clean["status"] = json!(status);
    }
    if kind == "exercise" {
        if hint > 0 {
            clean["hint_ms"] = json!(hint);
        }
        if feedback > 0 {
            clean["feedback_ms"] = json!(feedback);
        }
    }
    for field in ["skill_id", "exercise_id"] {
        if field == "skill_id" || kind == "exercise" {
            if let Some(key) = obj.get(field).and_then(short_id) {
                clean[field] = json!(key);
            }
        }
    }
    if let Some(choice) = choice {
        clean["choice"] = json!(choice);
    }
    if kind == "exercise" {
        match obj.get("cue_arm").and_then(Value::as_str) {
            Some(arm @ ("standard" | "pause")) => clean["cue_arm"] = json!(arm),
            Some(_) => return None,
            None => {}
        }
    }
    Some(clean)
}

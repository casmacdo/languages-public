//! Allowlist-only, text-free learning observations. Counters are client
//! observations, not authoritative grades or proof of attention.
use serde_json::Value;

pub const MAX_ACTIVE_MS: u64 = 3_600_000;
pub const MAX_OBSERVATION_BYTES: usize = 2048;

pub fn valid_observation_id(id: &str) -> bool {
    id.len() == 32
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
}

fn short_id(value: &Value) -> Option<&str> {
    value.as_str().filter(|s| {
        !s.is_empty()
            && s.len() <= 96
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
    if raw.len() > MAX_OBSERVATION_BYTES {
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
    let status = obj.get("status")?.as_str()?;
    let allowed: &[&str] = if kind == "decision" {
        if !matches!(
            status,
            "offered" | "selected" | "started" | "completed" | "abandoned"
        ) {
            return None;
        }
        let selected = match obj.get("choice")?.as_str()? {
            "practice" => 1,
            "resume" => 2,
            "word" => 4,
            "warmup" => 8,
            "listening" => 16,
            "repair" => 32,
            _ => return None,
        };
        if obj.contains_key("version") {
            if !matches!(
                obj.get("surface")?.as_str()?,
                "home" | "path" | "summary" | "handoff"
            ) {
                return None;
            }
            let mask = number(obj, "eligible", 63)??;
            if mask & selected == 0 {
                return None;
            }
        } else if obj.contains_key("surface") || obj.contains_key("eligible") {
            return None;
        }
        &["choice", "surface", "eligible"]
    } else {
        if !matches!(status, "open" | "checked" | "abandoned" | "completed") {
            return None;
        }
        short_id(obj.get("exercise_id")?)?;
        short_id(obj.get("skill_id")?)?;
        if let Some(decision) = obj.get("decision_id") {
            if !valid_observation_id(decision.as_str()?) {
                return None;
            }
        }
        if let Some(arm) = obj.get("cue_arm") {
            if !matches!(arm.as_str()?, "standard" | "pause") {
                return None;
            }
        }
        if obj.contains_key("version") && obj.contains_key("cue_arm") != obj.contains_key("cue_ms")
        {
            return None;
        }
        let active = number(obj, "active_ms", MAX_ACTIVE_MS)??;
        let feedback = number(obj, "feedback_ms", active)?.unwrap_or(0);
        let retrieval = active - feedback;
        number(obj, "first_input_ms", retrieval)?;
        number(obj, "hint_ms", retrieval)?;
        let assistance = number(obj, "assistance_ms", retrieval)?;
        if let Some(kind) = obj.get("help_kind") {
            assistance?;
            if !matches!(
                kind.as_str()?,
                "choices" | "hint" | "transcript" | "lesson" | "chat" | "glossary" | "solution"
            ) {
                return None;
            }
        }
        if obj.contains_key("repair_action")
            || obj.contains_key("repair_ms")
            || obj.contains_key("hide_ms")
        {
            let elapsed = number(obj, "repair_ms", active)??;
            if !matches!(status, "checked" | "completed")
                || !matches!(obj.get("repair_action")?.as_str()?, "retry" | "reveal")
                || number(obj, "hide_ms", active)?.is_some_and(|ms| ms < elapsed)
            {
                return None;
            }
        }
        number(obj, "cue_ms", retrieval)?;
        let revisions = number(obj, "revisions", 500)?.unwrap_or(0);
        number(obj, "check_edits", revisions)?;
        number(obj, "replays", 100)?;
        number(obj, "interruptions", 100)?;
        &[
            "exercise_id",
            "decision_id",
            "active_ms",
            "feedback_ms",
            "first_input_ms",
            "hint_ms",
            "assistance_ms",
            "help_kind",
            "repair_action",
            "repair_ms",
            "hide_ms",
            "interruptions",
            "revisions",
            "check_edits",
            "replays",
            "cue_arm",
            "cue_ms",
        ]
    };
    if obj.keys().any(|k| {
        !matches!(
            k.as_str(),
            "id" | "kind" | "status" | "revision" | "version" | "skill_id"
        ) && !allowed.contains(&k.as_str())
    }) {
        return None;
    }
    number(obj, "revision", 1000)?.filter(|&n| n > 0)?;
    if let Some(version) = obj.get("version") {
        if version.as_u64()? != 2 {
            return None;
        }
    }
    if let Some(skill) = obj.get("skill_id") {
        short_id(skill)?;
    }
    Some(body)
}

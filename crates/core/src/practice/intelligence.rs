//! Allowlist-only, text-free learning observations. Counters are client
//! observations, not authoritative grades or proof of attention.
use serde::de::{self, MapAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use std::fmt;

pub const MAX_ACTIVE_MS: u64 = 3_600_000;
pub const MAX_OBSERVATION_BYTES: usize = 2048;

/// Optional local practice-lab toggles. They are DTOs for attempt metadata,
/// never grades or scheduling inputs. The server rejects unknown flags.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct PracticeLabFlags {
    pub self_check_diff: bool,
    pub auto_parts: bool,
    pub peek_guard: bool,
    pub spelling_loop: bool,
    pub rule_scaffold: bool,
    pub speak_gate: bool,
}

impl<'de> Deserialize<'de> for PracticeLabFlags {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        const FIELDS: &[&str] = &[
            "self_check_diff",
            "auto_parts",
            "peek_guard",
            "spelling_loop",
            "rule_scaffold",
            "speak_gate",
        ];
        struct FlagsVisitor;
        impl<'de> Visitor<'de> for FlagsVisitor {
            type Value = PracticeLabFlags;

            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("a JSON object with named boolean lab flags")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut flags = PracticeLabFlags::default();
                let mut seen = 0u8;
                while let Some(key) = map.next_key::<String>()? {
                    let (bit, enabled) = match key.as_str() {
                        "self_check_diff" => (1, &mut flags.self_check_diff),
                        "auto_parts" => (2, &mut flags.auto_parts),
                        "peek_guard" => (4, &mut flags.peek_guard),
                        "spelling_loop" => (8, &mut flags.spelling_loop),
                        "rule_scaffold" => (16, &mut flags.rule_scaffold),
                        "speak_gate" => (32, &mut flags.speak_gate),
                        other => return Err(de::Error::unknown_field(other, FIELDS)),
                    };
                    if seen & bit != 0 {
                        return Err(de::Error::duplicate_field("lab flag"));
                    }
                    seen |= bit;
                    *enabled = map.next_value::<bool>()?;
                }
                Ok(flags)
            }
        }
        deserializer.deserialize_map(FlagsVisitor)
    }
}

impl PracticeLabFlags {
    pub fn any_enabled(self) -> bool {
        self.self_check_diff
            || self.auto_parts
            || self.peek_guard
            || self.spelling_loop
            || self.rule_scaffold
            || self.speak_gate
    }
}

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
        "correction" => "correction",
        "decision" => "decision",
        "audio" => "audio",
        "audio_exposure" => "audio_exposure",
        _ => return None,
    };
    let status = obj.get("status")?.as_str()?;
    let allowed: &[&str] = match kind {
        "correction" => {
            if !valid_observation_id(obj.get("presentation_id")?.as_str()?)
                || obj.get("version")?.as_u64()? != 2
                || obj.get("revision")?.as_u64()? != 1
                || obj.contains_key("skill_id")
                || !matches!(status, "matched" | "missed")
                || number(obj, "sequence", 1000)?? == 0
            {
                return None;
            }
            match obj.get("stage")?.as_str()? {
                "part" if number(obj, "part", 32)?? > 0 => {}
                "whole" | "rewrite_hidden" | "rewrite_visible" | "edit" | "spelling"
                    if !obj.contains_key("part") => {}
                _ => return None,
            }
            &["presentation_id", "sequence", "stage", "part"]
        }
        "decision" => {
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
                "reading" => 64,
                "speaking" => 128,
                "source" => 256,
                _ => return None,
            };
            if obj.contains_key("version") {
                if !matches!(
                    obj.get("surface")?.as_str()?,
                    "home" | "path" | "summary" | "handoff"
                ) {
                    return None;
                }
                let mask = number(obj, "eligible", 511)??;
                if mask & selected == 0 {
                    return None;
                }
                if let Some(action) = obj.get("action_id") {
                    let (kind, target) = action.as_str()?.split_once(':')?;
                    if kind != obj.get("choice")?.as_str()?
                        || target.is_empty()
                        || target.len() > 192
                        || !target
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"_-.:".contains(&b))
                    {
                        return None;
                    }
                }
            } else if obj.contains_key("surface")
                || obj.contains_key("eligible")
                || obj.contains_key("action_id")
            {
                return None;
            }
            &["choice", "surface", "eligible", "action_id"]
        }
        "audio_exposure" => {
            if status != "started"
                || obj.contains_key("skill_id")
                || obj.contains_key("exercise_id")
                || !valid_observation_id(obj.get("presentation_id")?.as_str()?)
            {
                return None;
            }
            number(obj, "slot_index", 10_000)??;
            &["presentation_id", "slot_index"]
        }
        "audio" => {
            if !matches!(status, "started" | "ended" | "interrupted" | "failed")
                || obj.contains_key("skill_id")
                || obj.contains_key("exercise_id")
                || !valid_observation_id(obj.get("presentation_id")?.as_str()?)
                || !valid_observation_id(obj.get("asset_ref")?.as_str()?)
                || !matches!(obj.get("role")?.as_str()?, "prompt" | "answer")
                || !matches!(obj.get("trigger")?.as_str()?, "auto" | "manual")
            {
                return None;
            }
            number(obj, "slot_index", 10_000)??;
            let duration = number(obj, "duration_ms", MAX_ACTIVE_MS)??;
            let coverage = number(obj, "coverage_ms", duration)??;
            let revision = number(obj, "revision", 2)??;
            if (status == "started" && (revision != 1 || duration != 0 || coverage != 0))
                || (status != "started" && revision != 2)
                || (status == "ended" && duration == 0)
            {
                return None;
            }
            &[
                "presentation_id",
                "slot_index",
                "asset_ref",
                "role",
                "trigger",
                "duration_ms",
                "coverage_ms",
            ]
        }
        _ => {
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
            if obj.contains_key("lab_shown")
                || obj.contains_key("lab_spoken")
                || obj.contains_key("lab_spelled")
            {
                let displays = obj.get("lab_shown")?;
                displays.as_object()?;
                let shown = PracticeLabFlags::deserialize(displays).ok()?;
                if !shown.any_enabled()
                    || obj
                        .get("lab_spoken")
                        .is_some_and(|v| !shown.speak_gate || v != true)
                    || obj
                        .get("lab_spelled")
                        .is_some_and(|v| !shown.spelling_loop || v != true)
                {
                    return None;
                }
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
            let revisions = number(obj, "revisions", 500)?.unwrap_or(0);
            number(obj, "check_edits", revisions)?;
            number(obj, "replays", 100)?;
            number(obj, "interruptions", 100)?;
            &[
                "exercise_id",
                "lab_shown",
                "lab_spoken",
                "lab_spelled",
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
            ]
        }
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
    if kind == "audio" {
        if obj.get("version")?.as_u64()? != 3 {
            return None;
        }
    } else if kind == "audio_exposure" {
        if obj.get("version")?.as_u64()? != 1 || obj.get("revision")?.as_u64()? != 1 {
            return None;
        }
    } else if let Some(version) = obj.get("version") {
        if version.as_u64()? != 2 {
            return None;
        }
    }
    if let Some(skill) = obj.get("skill_id") {
        short_id(skill)?;
    }
    Some(body)
}

//! One wire format and admission policy for Worker ingest and offline staging.
use super::{ContentOrigin, PracticeEpisode, PracticeSkill, TaskType};
use serde::Deserialize;
use std::collections::HashSet;

#[derive(Deserialize)]
pub struct PrivatePracticePack {
    pub pack_id: String,
    pub title: String,
    pub episodes: Vec<PracticeEpisode>,
    pub skills: Vec<PracticeSkill>,
}

impl PrivatePracticePack {
    /// Return the number of exercises, or a diagnostic safe for offline reports.
    pub fn validate(&self) -> Result<usize, String> {
        if self.pack_id.trim().is_empty() || self.title.trim().is_empty() {
            return Err("pack_id and title must be non-empty".into());
        }
        let mut ep_keys = HashSet::new();
        for ep in &self.episodes {
            if !ep_keys.insert((ep.cefr_band, ep.episode)) {
                return Err(format!(
                    "Duplicate episode ({:?}, {})",
                    ep.cefr_band, ep.episode
                ));
            }
        }
        validate_private_practice_skills(self.pack_id.trim(), &self.skills)
    }
}

pub fn validate_private_practice_skills(
    pack_id: &str,
    skills: &[PracticeSkill],
) -> Result<usize, String> {
    let francium_pilot = pack_id.starts_with("francium_pilot_");
    let mut skill_ids = HashSet::new();
    let mut total_exercises = 0;
    for (index, sk) in skills.iter().enumerate() {
        if !skill_ids.insert(sk.id.as_str()) {
            return Err(format!("skill[{index}]: duplicate skill_id"));
        }
        let minimum = if francium_pilot { 2 } else { 10 };
        if sk.exercises.len() < minimum {
            return Err(format!("skill[{index}] must have >= {minimum} exercises"));
        }
        if francium_pilot {
            if sk
                .exercises
                .iter()
                .any(|e| e.origin != ContentOrigin::Official || e.source_note.trim().is_empty())
            {
                return Err("Francium pilot items must retain official attribution".into());
            }
        } else {
            let challenges = sk.exercises.iter().filter(|e| {
                e.effective_task_type() == TaskType::IndependentSentence
                    || (sk.id.starts_with("sofad_cxn2_")
                        && e.effective_feature_tag() == "dictation"
                        && e.prompt_audio.is_some())
            });
            if challenges.take(2).count() < 2 {
                return Err(format!(
                    "skill[{index}] needs two sentence prompts or SOFAD dictations"
                ));
            }
        }
        total_exercises += sk.exercises.len();
    }
    Ok(total_exercises)
}

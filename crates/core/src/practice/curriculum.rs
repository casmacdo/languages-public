use crate::practice::{PracticeCurriculum, PracticeExercise, PracticeSkill, TimetableCalendar};
use std::sync::OnceLock;

const A2_EP1_4_JSON: &str = include_str!("../../data/practice_pack.json");

pub fn load_practice_curriculum() -> PracticeCurriculum {
    static BASE: OnceLock<PracticeCurriculum> = OnceLock::new();
    BASE.get_or_init(|| {
        serde_json::from_str(A2_EP1_4_JSON)
            .expect("embedded practice_pack.json must deserialize cleanly")
    })
    .clone()
}

pub fn find_skill<'a>(
    curriculum: &'a PracticeCurriculum,
    skill_id: &str,
) -> Option<&'a PracticeSkill> {
    curriculum.skills.iter().find(|s| s.id == skill_id)
}

pub fn find_exercise<'a>(
    curriculum: &'a PracticeCurriculum,
    exercise_id: &str,
) -> Option<&'a PracticeExercise> {
    curriculum
        .skills
        .iter()
        .flat_map(|s| s.exercises.iter())
        .chain(&curriculum.review_only)
        .find(|e| e.id == exercise_id)
}

pub fn find_calendar<'a>(
    curriculum: &'a PracticeCurriculum,
    calendar_id: &str,
) -> Option<&'a TimetableCalendar> {
    curriculum.calendars.iter().find(|c| c.id == calendar_id)
}

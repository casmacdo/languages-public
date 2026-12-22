//! Offline bridge for scripts/content_studio.py. Never echo the private input
//! or serde error text (which can contain an entire untrusted field).
use serde::Deserialize;
use std::collections::HashSet;
use std::io;
use std::process::ExitCode;
use tutor_core::practice::{
    curriculum::{find_exercise, find_skill, load_practice_curriculum},
    grader::grade_answer,
    private_pack::PrivatePracticePack,
    PracticeExercise, TaskType,
};

#[derive(Deserialize)]
struct Staging {
    pack: PrivatePracticePack,
    staged_ids: HashSet<String>,
}

fn check_grading(ex: &PracticeExercise) -> Result<(), &'static str> {
    if ex.effective_task_type() == TaskType::SelfAssessedOpen {
        let mut ids = HashSet::new();
        if !ex.accepted.is_empty()
            || !ex.quebec_accepted.is_empty()
            || !ex.choices.is_empty()
            || ex
                .model_answer
                .as_deref()
                .is_none_or(|a| a.trim().is_empty())
            || ex.model_answer_origin.is_none()
            || ex.open_criteria.is_empty()
            || ex.open_criteria.iter().any(|c| {
                c.id.trim().is_empty()
                    || !ids.insert(&c.id)
                    || c.label.trim().is_empty()
                    || c.required_any_tokens.is_empty()
                    || c.required_any_tokens
                        .iter()
                        .any(|tok| tok.trim().is_empty())
            })
        {
            return Err(
                "open tasks require an attributed model, meaningful criteria and no objective keys",
            );
        }
        let preview = grade_answer(ex, ex.model_answer.as_deref().unwrap_or_default(), None);
        if !preview.needs_self_check || preview.open_criteria_results.iter().any(|c| !c.met) {
            return Err("open model does not meet its own criteria");
        }
        return Ok(());
    }
    if !ex.open_criteria.is_empty() {
        return Err("open criteria override objective grading");
    }
    let accepts = |answer: &str| grade_answer(ex, answer, None).passed;
    if ex.accepted.is_empty() || ex.accepted.iter().any(|a| !accepts(a)) {
        return Err("objective item needs accepted answers that pass the grader");
    }
    let written = ex.required_register.as_deref() == Some("written");
    if ex
        .quebec_accepted
        .iter()
        .any(|v| accepts(&v.text) == written)
    {
        return Err("variant does not match requested register");
    }
    if !ex.choices.is_empty()
        && (ex.choices.len() < 2 || ex.choices.iter().filter(|c| accepts(c)).count() != 1)
    {
        return Err("expected exactly one correct graded choice and at least one distractor");
    }
    if ex
        .diagnostics
        .iter()
        .flat_map(|r| &r.wrong_patterns)
        .any(|a| accepts(a))
    {
        return Err("diagnostic wrong form passes the grader");
    }
    Ok(())
}

fn main() -> ExitCode {
    let Ok(input) = serde_json::from_reader::<_, Staging>(io::stdin().lock()) else {
        println!("invalid Worker pack shape");
        return ExitCode::FAILURE;
    };
    if let Err(message) = input.pack.validate() {
        println!("{message}");
        return ExitCode::FAILURE;
    }
    let curriculum = load_practice_curriculum();
    if input
        .pack
        .skills
        .iter()
        .any(|sk| find_skill(&curriculum, &sk.id).is_some())
    {
        println!("skill id collision with built-in curriculum");
        return ExitCode::FAILURE;
    }
    for (index, ex) in input
        .pack
        .skills
        .iter()
        .flat_map(|s| &s.exercises)
        .enumerate()
    {
        if find_exercise(&curriculum, &ex.id).is_some() {
            println!("exercise[{index}]: id collision with built-in curriculum");
            return ExitCode::FAILURE;
        }
        if input.staged_ids.contains(&ex.id) {
            if let Err(message) = check_grading(ex) {
                println!("exercise[{index}]: {message}");
                // The shape is valid: Studio can still report missing source keys.
                return ExitCode::from(2);
            }
        }
    }
    ExitCode::SUCCESS
}

use tutor_core::curriculum_graph::{
    evaluate_embedded_graph, load_curriculum_graph, validate_curriculum_graph,
};
use tutor_core::practice::curriculum::{find_exercise, load_practice_curriculum};
use tutor_core::practice::grader::grade_answer;
use tutor_core::taxonomy::QcLevel;

#[test]
fn embedded_practice_pack_and_curriculum_graph_work_end_to_end() {
    let cur = load_practice_curriculum();
    assert!(
        !cur.skills.is_empty(),
        "embedded practice pack must contain at least one skill"
    );
    let skill = &cur.skills[0];
    let exercise = skill
        .exercises
        .iter()
        .find(|ex| !ex.accepted.is_empty())
        .expect("demo/full pack must include a gradable exercise");
    assert!(
        find_exercise(&cur, &exercise.id).is_some(),
        "exercise lookup must find the loaded exercise"
    );
    let grade = grade_answer(exercise, &exercise.accepted[0], None);
    assert!(
        grade.passed,
        "stored accepted answer should pass for {}: {}",
        exercise.id, grade.reason
    );

    let graph = load_curriculum_graph();
    assert!(
        !graph.objectives.is_empty(),
        "embedded graph must contain at least one objective"
    );
    validate_curriculum_graph(&graph).expect("embedded graph must validate");
    let eval = evaluate_embedded_graph(&[], QcLevel::Qc3, &[]);
    assert_eq!(eval.total_count, graph.objectives.len());
    assert!(
        eval.competency_for_skill(&skill.id).is_some(),
        "embedded graph must map the first skill to a competency objective"
    );
}

// @generated-style demo fixture for the public repository. Replace with your
// own generated graph data when running a full private deployment.
use crate::curriculum_graph::{
    ObjectiveKind, StaticGraphSource, StaticObjective, StaticProvenanceRecord,
};
use crate::models::CefrBand;
use crate::practice::ContentOrigin;
use crate::taxonomy::{QcLevel, SkillModality};

pub static NOTES: &str = "Small original demo graph for the public repository. Replace with your own licensed content. Mastery and priority are computed in tutor_core from learner evidence.";

pub static SOURCES: &[StaticGraphSource] = &[StaticGraphSource {
    id: "demo_content",
    title: "Public public demo fixture",
    url: "https://example.com/languages-demo",
    license: "MIT",
    attribution: "Languages contributors",
}];

pub static PROVENANCE: &[StaticProvenanceRecord] = &[StaticProvenanceRecord {
    id: "prov_demo",
    source_url: None,
    license: "MIT",
    attribution: "Languages contributors",
    checksum_sha256: None,
}];

pub static OBJECTIVES: &[StaticObjective] = &[
    StaticObjective {
        id: "skill.demo_greetings",
        kind: ObjectiveKind::Competency,
        title: "Saluer et se présenter",
        description_en: "Greet someone and introduce yourself in French.",
        cefr_band: CefrBand::A2,
        qc_level: QcLevel::Qc3,
        modalities: &[
            SkillModality::CO,
            SkillModality::PO,
            SkillModality::CE,
            SkillModality::PE,
        ],
        prerequisites: &[],
        related: &[],
        frequency_per_million: None,
        tags: &["practice_skill", "demo"],
        skill_ids: &["demo_greetings"],
        content_origin: ContentOrigin::PracticeVariation,
        provenance_id: "prov_demo",
        source_ref: "Original public repository demo fixture",
    },
    StaticObjective {
        id: "skill.demo_polite_questions",
        kind: ObjectiveKind::Competency,
        title: "Poser une question polie",
        description_en: "Use « Est-ce que » to turn a statement into a polite question.",
        cefr_band: CefrBand::A2,
        qc_level: QcLevel::Qc3,
        modalities: &[
            SkillModality::CO,
            SkillModality::PO,
            SkillModality::CE,
            SkillModality::PE,
        ],
        prerequisites: &["skill.demo_greetings"],
        related: &[],
        frequency_per_million: None,
        tags: &["practice_skill", "demo"],
        skill_ids: &["demo_polite_questions"],
        content_origin: ContentOrigin::PracticeVariation,
        provenance_id: "prov_demo",
        source_ref: "Original public repository demo fixture",
    },
    StaticObjective {
        id: "lexeme.bonjour.demo",
        kind: ObjectiveKind::Lexeme,
        title: "bonjour",
        description_en: "Demo lexical building block for the public repository.",
        cefr_band: CefrBand::A1,
        qc_level: QcLevel::Qc1,
        modalities: &[
            SkillModality::CO,
            SkillModality::PO,
            SkillModality::CE,
            SkillModality::PE,
        ],
        prerequisites: &[],
        related: &[],
        frequency_per_million: Some(120.5),
        tags: &["flelex", "demo"],
        skill_ids: &["demo_greetings"],
        content_origin: ContentOrigin::PracticeVariation,
        provenance_id: "prov_demo",
        source_ref: "Original public repository demo fixture",
    },
];

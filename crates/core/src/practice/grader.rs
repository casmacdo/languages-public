use crate::fsrs::ErrorSeverity;
use crate::practice::{AccentPolicy, ContentOrigin, OpenCriterion, PracticeExercise, TaskType};
use crate::taxonomy::ErrorCategory;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiffKind {
    Equal,
    Wrong,
    Missing,
    AccentOnly,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffSegment {
    pub text: String,
    pub kind: DiffKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenCriterionResult {
    pub id: String,
    pub label: String,
    pub met: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GradeVerdict {
    Exact,
    QuebecVariant,
    MinorAccent,
    UnmetRequestedForm,
    GrammarError,
    UncertainWording,
    NeedsSelfCheck,
    Empty,
}

impl GradeVerdict {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Exact => "exact",
            Self::QuebecVariant => "quebec_variant",
            Self::MinorAccent => "minor_accent",
            Self::UnmetRequestedForm => "unmet_requested_form",
            Self::GrammarError => "grammar_error",
            Self::UncertainWording => "uncertain_wording",
            Self::NeedsSelfCheck => "needs_self_check",
            Self::Empty => "empty",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GradeResult {
    pub passed: bool,
    pub verdict: GradeVerdict,
    pub attempt_consumed: bool,
    pub is_open_task: bool,
    pub needs_self_check: bool,
    pub self_assessed_only: bool,
    pub expected_primary: String,
    pub matched_text: Option<String>,
    pub accent_only_issue: bool,
    pub quebec_variant_used: bool,
    pub register_note: Option<String>,
    pub reason: String,
    pub repair_clue: Option<String>,
    pub error_category: Option<ErrorCategory>,
    pub error_severity: ErrorSeverity,
    pub diff: Vec<DiffSegment>,
    pub open_criteria_results: Vec<OpenCriterionResult>,
    pub model_answer: Option<String>,
    pub model_answer_origin: Option<ContentOrigin>,
}

/// Folds common Unicode NFD combining diacritics into NFC precomposed characters
/// so browser/OS NFD French inputs match NFC keys deterministically without extra crates.
pub fn fold_combining_marks_to_nfc(input: &str) -> String {
    let chars: Vec<char> = input.chars().collect();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while i < chars.len() {
        let base = chars[i];
        if i + 1 < chars.len() {
            let comb = chars[i + 1];
            let combined = match (base, comb) {
                ('a', '\u{0300}') => Some('à'),
                ('A', '\u{0300}') => Some('À'),
                ('a', '\u{0302}') => Some('â'),
                ('A', '\u{0302}') => Some('Â'),
                ('e', '\u{0301}') => Some('é'),
                ('E', '\u{0301}') => Some('É'),
                ('e', '\u{0300}') => Some('è'),
                ('E', '\u{0300}') => Some('È'),
                ('e', '\u{0302}') => Some('ê'),
                ('E', '\u{0302}') => Some('Ê'),
                ('e', '\u{0308}') => Some('ë'),
                ('E', '\u{0308}') => Some('Ë'),
                ('i', '\u{0302}') => Some('î'),
                ('I', '\u{0302}') => Some('Î'),
                ('i', '\u{0308}') => Some('ï'),
                ('I', '\u{0308}') => Some('Ï'),
                ('o', '\u{0302}') => Some('ô'),
                ('O', '\u{0302}') => Some('Ô'),
                ('u', '\u{0300}') => Some('ù'),
                ('U', '\u{0300}') => Some('Ù'),
                ('u', '\u{0302}') => Some('û'),
                ('U', '\u{0302}') => Some('Û'),
                ('u', '\u{0308}') => Some('ü'),
                ('U', '\u{0308}') => Some('Ü'),
                ('c', '\u{0327}') => Some('ç'),
                ('C', '\u{0327}') => Some('Ç'),
                _ => None,
            };
            if let Some(c) = combined {
                out.push(c);
                i += 2;
                continue;
            }
        }
        out.push(base);
        i += 1;
    }
    out
}

/// Normalizes French text for comparison: NFC folding, curly apostrophes, NBSP/NNBSP,
/// French punctuation spacing, trailing sentence punctuation, and whitespace.
pub fn normalize_french(input: &str) -> String {
    let nfc = fold_combining_marks_to_nfc(input);
    let mut cleaned = String::with_capacity(nfc.len());
    for ch in nfc.chars() {
        let mapped = match ch {
            '’' | '‘' | '`' | 'ʼ' => '\'',
            '\u{00A0}' | '\u{202F}' | '\u{2009}' => ' ',
            '«' | '»' | '"' | '“' | '”' => ' ',
            'œ' => 'œ',
            'Œ' => 'œ',
            _ => ch,
        };
        for lc in mapped.to_lowercase() {
            cleaned.push(lc);
        }
    }

    // Collapse whitespace and trim trailing sentence punctuation (. ! ? : ;)
    let collapsed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    // Remove space before French punctuation or around apostrophes
    let no_punct_space = collapsed
        .replace(" ?", "?")
        .replace(" !", "!")
        .replace(" :", ":")
        .replace(" ;", ";")
        .replace(" ,", ",")
        .replace("' ", "'");
    no_punct_space
        .trim_matches(|c: char| matches!(c, '.' | '!' | '?' | ' '))
        .to_string()
}

/// Comma-optional normalization so adverbial punctuation ("Le matin, je..." vs "Le matin je...")
/// matches deterministically without altering `normalize_french`.
pub fn normalize_for_match(input: &str) -> String {
    let normalized = normalize_french(input);
    let chars: Vec<char> = normalized.chars().collect();
    let mut time_spaced = String::with_capacity(normalized.len() + 4);
    for (i, &ch) in chars.iter().enumerate() {
        if ch == 'h' {
            let prev_digit = i > 0 && chars[i - 1].is_ascii_digit();
            let next_digit = i + 1 < chars.len() && chars[i + 1].is_ascii_digit();
            if prev_digit || next_digit {
                if prev_digit && !time_spaced.ends_with(' ') {
                    time_spaced.push(' ');
                }
                time_spaced.push('h');
                if next_digit {
                    time_spaced.push(' ');
                }
                continue;
            }
        }
        time_spaced.push(ch);
    }
    time_spaced
        .replace([',', ';', '.', '!', '?', ':', '…'], " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn contains_bounded_phrase(haystack: &str, needle: &str) -> bool {
    let needle = needle.trim();
    if needle.is_empty() {
        return false;
    }
    let starts_word = needle.chars().next().is_some_and(|c| c.is_alphanumeric());
    let ends_word = needle
        .chars()
        .next_back()
        .is_some_and(|c| c.is_alphanumeric());
    let mut from = 0usize;
    while let Some(rel) = haystack[from..].find(needle) {
        let idx = from + rel;
        let end = idx + needle.len();
        let before = haystack[..idx].chars().next_back();
        let after = haystack[end..].chars().next();
        let ok_before = !starts_word || before.is_none_or(|c| !(c.is_alphanumeric() || c == '\''));
        let ok_after = !ends_word || after.is_none_or(|c| !(c.is_alphanumeric() || c == '\''));
        if ok_before && ok_after {
            return true;
        }
        from = end;
        if from >= haystack.len() {
            break;
        }
    }
    false
}

pub fn strip_accents(input: &str) -> String {
    let norm = normalize_french(input);
    let mut out = String::with_capacity(norm.len());
    for ch in norm.chars() {
        match ch {
            'à' | 'â' | 'ä' => out.push('a'),
            'é' | 'è' | 'ê' | 'ë' => out.push('e'),
            'î' | 'ï' => out.push('i'),
            'ô' | 'ö' => out.push('o'),
            'ù' | 'û' | 'ü' => out.push('u'),
            'ç' => out.push('c'),
            'œ' => out.push_str("oe"),
            'æ' => out.push_str("ae"),
            _ => out.push(ch),
        }
    }
    out
}

fn build_diff(learner: &str, expected: &str) -> Vec<DiffSegment> {
    let l_norm = normalize_french(learner);
    let e_norm = normalize_french(expected);
    let l_words: Vec<&str> = l_norm.split_whitespace().collect();
    let e_words: Vec<&str> = e_norm.split_whitespace().collect();

    if l_words.is_empty() {
        return e_words
            .into_iter()
            .map(|w| DiffSegment {
                text: w.to_string(),
                kind: DiffKind::Missing,
            })
            .collect();
    }

    // Align a shared tail before comparing the middle, so one omitted word
    // doesn't turn every later word into a substitution.
    let tail = l_words
        .iter()
        .rev()
        .zip(e_words.iter().rev())
        .take_while(|(l, e)| l == e)
        .count();
    let equal_tail = &e_words[e_words.len() - tail..];
    let l_words = &l_words[..l_words.len() - tail];
    let e_words = &e_words[..e_words.len() - tail];
    let max_len = l_words.len().max(e_words.len());
    let mut segs = Vec::with_capacity(max_len);
    for idx in 0..max_len {
        match (l_words.get(idx), e_words.get(idx)) {
            (Some(&lw), Some(&ew)) => {
                if lw == ew {
                    segs.push(DiffSegment {
                        text: ew.to_string(),
                        kind: DiffKind::Equal,
                    });
                } else if strip_accents(lw) == strip_accents(ew) {
                    segs.push(DiffSegment {
                        text: format!("{lw} → {ew}"),
                        kind: DiffKind::AccentOnly,
                    });
                } else {
                    segs.push(DiffSegment {
                        text: format!("{lw} → {ew}"),
                        kind: DiffKind::Wrong,
                    });
                }
            }
            (None, Some(&ew)) => segs.push(DiffSegment {
                text: ew.to_string(),
                kind: DiffKind::Missing,
            }),
            (Some(&lw), None) => segs.push(DiffSegment {
                text: format!("extra: {lw}"),
                kind: DiffKind::Wrong,
            }),
            (None, None) => {}
        }
    }
    segs.extend(equal_tail.iter().map(|word| DiffSegment {
        text: (*word).to_owned(),
        kind: DiffKind::Equal,
    }));
    segs
}

fn check_generic_french_diagnostics(
    norm_learner: &str,
    expected_primary: &str,
) -> Option<(String, ErrorCategory)> {
    // 1. Missing elision before vowel/mute-h
    const ELISION_PAIRS: &[(&str, &str)] = &[
        ("je ai", "j'ai"),
        ("je etudie", "j'étudie"),
        ("je étudie", "j'étudie"),
        ("je habite", "j'habite"),
        ("je aime", "j'aime"),
        ("me habille", "m'habille"),
        ("te habilles", "t'habilles"),
        ("se habille", "s'habille"),
        ("se habillent", "s'habillent"),
        ("te appelles", "t'appelles"),
        ("se appelle", "s'appelle"),
        ("ne ai", "n'ai"),
        ("ne etudie", "n'étudie"),
        ("ne étudie", "n'étudie"),
        ("ne aime", "n'aime"),
        ("ne habite", "n'habite"),
    ];
    let stripped = strip_accents(norm_learner);
    for (bad, good) in ELISION_PAIRS {
        if contains_bounded_phrase(norm_learner, bad) || contains_bounded_phrase(&stripped, bad) {
            return Some((
                format!("Missing elision before a vowel or mute h: write « {good} »."),
                ErrorCategory::LiaisonElision,
            ));
        }
    }

    // Generic elision check for adjacent tokens such as « je inscrire » or
    // « le enfant » (mute-h pairs stay in the explicit table above).
    let starts_with_vowel = |word: &str| {
        word.chars().next().is_some_and(|c| {
            matches!(
                c,
                'a' | 'e'
                    | 'i'
                    | 'o'
                    | 'u'
                    | 'y'
                    | 'à'
                    | 'â'
                    | 'ä'
                    | 'é'
                    | 'è'
                    | 'ê'
                    | 'ë'
                    | 'î'
                    | 'ï'
                    | 'ô'
                    | 'ö'
                    | 'ù'
                    | 'û'
                    | 'ü'
                    | 'œ'
                    | 'æ'
            )
        })
    };
    let tokens_vec: Vec<&str> = norm_learner.split_whitespace().collect();
    for pair in tokens_vec.windows(2) {
        let elided = match pair[0] {
            "je" => Some("j'"),
            "me" => Some("m'"),
            "te" => Some("t'"),
            "se" => Some("s'"),
            "ne" => Some("n'"),
            "de" => Some("d'"),
            "que" => Some("qu'"),
            "le" | "la" => Some("l'"),
            "si" if pair[1] == "il" || pair[1] == "ils" => Some("s'"),
            _ => None,
        };
        if let Some(prefix) = elided {
            let needs_elision = if pair[0] == "si" {
                pair[1] == "il" || pair[1] == "ils"
            } else {
                starts_with_vowel(pair[1])
            };
            if needs_elision {
                return Some((
                    format!(
                        "Missing elision before a vowel or mute h: join « {} » and « {} » as « {}{} ».",
                        pair[0], pair[1], prefix, pair[1]
                    ),
                    ErrorCategory::LiaisonElision,
                ));
            }
        }
    }

    // 1b. An imperative keeps no subject pronoun or hyphen (e.g. « Ajoute-tu » → « Ajoute »).
    let expected_norm = normalize_french(expected_primary);
    for pronoun in ["tu", "vous", "nous", "il", "elle", "on", "ils", "elles"] {
        let suffix = format!("-{pronoun}");
        let learner_has = norm_learner
            .split_whitespace()
            .any(|tok| tok.ends_with(&suffix));
        let expected_has = expected_norm
            .split_whitespace()
            .any(|tok| tok.ends_with(&suffix));
        if learner_has && !expected_has {
            return Some((
                format!(
                    "An imperative does not keep a subject pronoun or hyphen: drop « -{pronoun} » and write the verb alone."
                ),
                ErrorCategory::PronounPlacement,
            ));
        }
    }

    // 2. Reflexive negation word-order inversion (e.g. "je me ne..." instead of "je ne me...")
    for bad_order in ["me ne", "te ne", "se ne", "nous nous ne", "vous vous ne"] {
        if contains_bounded_phrase(norm_learner, bad_order) {
            return Some((
                "Word order: put « ne / n' » before the reflexive pronoun (sujet + ne + pronom + verbe + pas).".into(),
                ErrorCategory::NegationStructure,
            ));
        }
    }

    // 3. Spoken ne-drop on a written negation item
    let norm_exp = normalize_french(expected_primary);
    if (norm_exp.contains(" ne ") || norm_exp.contains(" n'"))
        && !contains_bounded_phrase(norm_learner, "ne")
        && !contains_bounded_phrase(norm_learner, "n'")
        && contains_bounded_phrase(norm_learner, "pas")
    {
        return Some((
            "In spoken Québec French, « ne » is often dropped, but in standard writing keep « ne / n' » before the verb (or pronoun).".into(),
            ErrorCategory::NegationStructure,
        ));
    }

    // 4. Mixed tu/vous markers inside one response
    let tokens: Vec<&str> = norm_learner
        .split(|c: char| !c.is_alphabetic() && c != '\'')
        .filter(|t| !t.is_empty())
        .collect();
    let has_tu = tokens
        .iter()
        .any(|t| matches!(*t, "tu" | "ton" | "ta" | "tes" | "toi" | "te"));
    let has_vous = tokens
        .iter()
        .any(|t| matches!(*t, "vous" | "votre" | "vos"));
    if has_tu && has_vous {
        return Some((
            "Mixed « tu » and « vous » in the same answer; keep one register consistent.".into(),
            ErrorCategory::RegisterMismatch,
        ));
    }

    // 5. Reflexive subject-pronoun clashes (e.g. "je se lève", "tu se lèves", "on nous")
    const REFLEXIVE_CLASHES: &[(&str, &str)] = &[
        (
            "je se ",
            "With « je », use the reflexive pronoun « me » (not « se »).",
        ),
        (
            "je s'",
            "With « je », use « m' » before a vowel/mute h (not « s' »).",
        ),
        (
            "tu se ",
            "With « tu », use the reflexive pronoun « te » (not « se »).",
        ),
        (
            "tu s'",
            "With « tu », use « t' » before a vowel/mute h (not « s' »).",
        ),
        ("nous se ", "With « nous », repeat « nous » (not « se »)."),
        ("vous se ", "With « vous », repeat « vous » (not « se »)."),
        ("on nous ", "With « on », use « se » (not « nous »)."),
    ];
    for (pat, msg) in REFLEXIVE_CLASHES {
        if contains_bounded_phrase(norm_learner, pat) || contains_bounded_phrase(&stripped, pat) {
            return Some(((*msg).to_string(), ErrorCategory::PronounPlacement));
        }
    }

    None
}

fn full_sentence_candidate(exercise: &PracticeExercise, fill: &str) -> Option<String> {
    if exercise.sentence_before.is_none() && exercise.sentence_after.is_none() {
        return None;
    }
    let before = exercise.sentence_before.as_deref().unwrap_or("");
    let after = exercise.sentence_after.as_deref().unwrap_or("");
    let fill = fill.trim();

    let mut out = String::from(before);
    if !out.is_empty()
        && !fill.is_empty()
        && !out.ends_with(|c: char| c.is_whitespace() || matches!(c, '\'' | '’' | '-'))
        && !fill.starts_with(['.', ',', '!', '?', ':', ';', '-'])
    {
        out.push(' ');
    }
    out.push_str(fill);
    if !after.is_empty() {
        if !out.is_empty()
            && !out.ends_with(|c: char| c.is_whitespace() || matches!(c, '\'' | '’' | '-'))
            && !after.starts_with(|c: char| {
                c.is_whitespace() || matches!(c, '.' | ',' | '!' | '?' | ':' | ';' | '-')
            })
        {
            out.push(' ');
        }
        out.push_str(after);
    }
    Some(out)
}

fn listening_text(text: &str) -> String {
    text.replace("- ", "-")
        .replace(" -", "-")
        .trim_start_matches(['–', '—'])
        .trim()
        .to_owned()
}

/// Splits a long full-sentence answer into two or three manageable chunks at
/// natural connectors so feedback can model one part at a time. Returns empty
/// for short answers or sentences without a clean connector boundary.
pub fn split_sentence_parts(sentence: &str) -> Vec<String> {
    let trimmed = sentence.trim();
    if trimmed.split_whitespace().count() < 6 {
        return Vec::new();
    }
    for sep in [
        " ; ",
        " et ",
        " mais ",
        " puis ",
        " parce que ",
        " donc ",
        " alors ",
        " avec ",
        " l'année ",
        " l’année ",
    ] {
        let Some(idx) = trimmed.find(sep) else {
            continue;
        };
        let left = trimmed[..idx].trim();
        let right = trimmed[idx..]
            .trim()
            .trim_start_matches(sep.trim())
            .trim_start_matches(|c: char| c == ';' || c.is_whitespace())
            .trim();
        let min_right = match sep {
            " l'année " | " l’année " => 1,
            _ => 3,
        };
        if left.split_whitespace().count() >= 3 && right.split_whitespace().count() >= min_right {
            let right = if sep == " ; " {
                right.to_string()
            } else {
                format!("{} {right}", sep.trim())
            };
            return vec![left.to_string(), right];
        }
    }
    Vec::new()
}

#[derive(Debug, Serialize)]
pub struct SentenceRepair {
    pub before: String,
    pub target: String,
    pub after: String,
    pub full_attempt: bool,
    pub clue: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parts: Vec<String>,
}

/// Keep the stored answer and diagnostic intact. Compare like with like for display.
pub fn sentence_repair(
    ex: &PracticeExercise,
    input: &str,
    grade: &mut GradeResult,
) -> Option<SentenceRepair> {
    if grade.passed || !grade.attempt_consumed || grade.is_open_task || grade.needs_self_check {
        return None;
    }
    let target = grade.expected_primary.trim();
    if target.is_empty() || !target.chars().any(char::is_alphabetic) {
        return None;
    }
    let standalone = ex.sentence_before.is_none() && ex.sentence_after.is_none();
    let (before, target_text, after, full) = if standalone {
        if target.split_whitespace().count() < 4 {
            return None;
        }
        (
            String::new(),
            target.to_string(),
            String::new(),
            target.to_string(),
        )
    } else {
        let sentence = full_sentence_candidate(ex, target)?;
        let pos = ex.sentence_before.as_deref().unwrap_or("").len();
        let start = pos + sentence[pos..].find(target)?;
        let before = sentence[..start].replace("- ", "-");
        let after = sentence[start + target.len()..].replace("- ", "-");
        let full = format!("{before}{target}{after}");
        (before, target.to_string(), after, full)
    };
    let answer = normalize_for_match(&listening_text(input));
    let reference = normalize_for_match(&listening_text(&full));
    let full_attempt = standalone
        || (answer.split_whitespace().count() > target_text.split_whitespace().count()
            && (answer.split_whitespace().count() * 2 >= reference.split_whitespace().count()
                || answer.starts_with(&normalize_for_match(&before)) && !before.is_empty()));
    let preferred_rule = grade
        .repair_clue
        .as_deref()
        .filter(|clue| ex.hint.as_deref() != Some(*clue))
        .map(str::to_string);
    let clue = if full_attempt {
        grade.diff = build_diff(&answer, &reference);
        let changes: Vec<_> = grade
            .diff
            .iter()
            .filter(|s| s.kind != DiffKind::Equal)
            .collect();
        if changes.len() == 1 && changes[0].kind == DiffKind::Wrong {
            if let Some(rule) = preferred_rule {
                rule
            } else {
                let wrong = changes[0].text.split(" → ").next()?;
                format!("Check « {wrong} ». Try correcting just that part.")
            }
        } else if changes.len() == 1 && changes[0].kind == DiffKind::AccentOnly {
            let pair = changes[0].text.split(" → ").next()?;
            format!("Check the accent on « {pair} », then try the full sentence again.")
        } else if changes.len() == 1 && changes[0].kind == DiffKind::Missing {
            format!("Check the missing word « {} ».", changes[0].text)
        } else {
            "Check the model sentence, then retype the full sentence from memory.".into()
        }
    } else {
        grade
            .repair_clue
            .clone()
            .unwrap_or_else(|| "Try the missing part again.".into())
    };
    let parts = if full_attempt {
        split_sentence_parts(&full)
    } else {
        Vec::new()
    };
    Some(SentenceRepair {
        before,
        target: target_text,
        after,
        full_attempt,
        clue,
        parts,
    })
}

fn has_french_clause_marker(norm: &str) -> bool {
    let tokens: Vec<&str> = norm
        .split(|c: char| !c.is_alphabetic() && c != '\'')
        .filter(|t| !t.is_empty())
        .collect();
    tokens.iter().any(|t| {
        matches!(
            *t,
            "je" | "tu"
                | "il"
                | "elle"
                | "on"
                | "nous"
                | "vous"
                | "ils"
                | "elles"
                | "c'est"
                | "est-ce"
        ) || t.starts_with("j'")
    })
}

fn criterion_clean_text(input: &str) -> String {
    input.replace(
        |c: char| {
            matches!(
                c,
                ',' | ';'
                    | ':'
                    | '.'
                    | '!'
                    | '?'
                    | '('
                    | ')'
                    | '['
                    | ']'
                    | '{'
                    | '}'
                    | '"'
                    | '«'
                    | '»'
            )
        },
        " ",
    )
}

fn contains_token_or_phrase(haystack: &str, needle: &str) -> bool {
    let words: Vec<&str> = needle
        .split_whitespace()
        .map(|tok| tok.trim_matches(|c: char| !c.is_alphanumeric() && c != '\'' && c != '-'))
        .filter(|tok| !tok.is_empty())
        .collect();
    if words.is_empty() {
        return false;
    }
    let hay_tokens: Vec<&str> = haystack
        .split_whitespace()
        .map(|tok| tok.trim_matches(|c: char| !c.is_alphanumeric() && c != '\'' && c != '-'))
        .filter(|tok| !tok.is_empty())
        .collect();
    if words.len() == 1 {
        let n = words[0];
        return hay_tokens
            .iter()
            .any(|tok| *tok == n || tok.split(['\'', '-']).any(|part| part == n));
    }
    let padded = format!(" {} ", hay_tokens.join(" "));
    padded.contains(&format!(" {} ", words.join(" ")))
}

fn matches_required_time(answer: &str, forms: &[String]) -> bool {
    if forms.is_empty() {
        return true;
    }
    // Match a whole clock expression, not e.g. « huit heures » inside « huit heures trente ».
    let padded = format!(" {answer} ");
    forms.iter().any(|form| {
        let Some((before, after)) = padded.split_once(&format!(" {form} ")) else {
            return false;
        };
        // A following number can extend an otherwise correct whole hour.
        if let Some(minutes) = after.split_whitespace().next() {
            let first = minutes.split('-').next().unwrap_or_default();
            if [
                "une",
                "deux",
                "trois",
                "quatre",
                "cinq",
                "six",
                "sept",
                "huit",
                "neuf",
                "dix",
                "onze",
                "douze",
                "treize",
                "quatorze",
                "quinze",
                "seize",
                "vingt",
                "trente",
                "quarante",
                "cinquante",
            ]
            .contains(&first)
            {
                return false;
            }
        }
        !before
            .split_whitespace()
            .chain(after.split_whitespace())
            .any(|word| {
                word.contains(|c: char| c.is_ascii_digit())
                    || matches!(
                        word,
                        "h" | "heure"
                            | "heures"
                            | "midi"
                            | "minuit"
                            | "quart"
                            | "demie"
                            | "moins"
                            | "minutes"
                    )
            })
    })
}

pub fn grade_closed_answer(exercise: &PracticeExercise, learner_answer: &str) -> GradeResult {
    grade_closed_answer_with_self_check(exercise, learner_answer, None)
}

fn grade_closed_answer_with_self_check(
    exercise: &PracticeExercise,
    learner_answer: &str,
    self_check_passed: Option<bool>,
) -> GradeResult {
    let expected_primary = exercise.accepted.first().cloned().unwrap_or_default();
    let is_punct_target = exercise
        .accepted
        .iter()
        .any(|a| !a.trim().is_empty() && normalize_french(a).is_empty());
    if is_punct_target {
        let trimmed = learner_answer.trim();
        if trimmed.is_empty() {
            return GradeResult {
                passed: false,
                verdict: GradeVerdict::Empty,
                attempt_consumed: false,
                is_open_task: false,
                needs_self_check: false,
                self_assessed_only: false,
                expected_primary,
                matched_text: None,
                accent_only_issue: false,
                quebec_variant_used: false,
                register_note: None,
                reason: "Type your answer before checking.".into(),
                repair_clue: None,
                error_category: None,
                error_severity: ErrorSeverity::None,
                diff: vec![],
                open_criteria_results: vec![],
                model_answer: None,
                model_answer_origin: None,
            };
        }
        if let Some(matched) = exercise.accepted.iter().find(|a| {
            let target = a.trim();
            trimmed == target
                || full_sentence_candidate(exercise, target).is_some_and(|full| {
                    normalize_for_match(&full) == normalize_for_match(trimmed)
                        && trimmed.ends_with(target)
                })
        }) {
            return GradeResult {
                passed: true,
                verdict: GradeVerdict::Exact,
                attempt_consumed: true,
                is_open_task: false,
                needs_self_check: false,
                self_assessed_only: false,
                expected_primary,
                matched_text: Some(matched.clone()),
                accent_only_issue: false,
                quebec_variant_used: false,
                register_note: None,
                reason: "Exact match.".into(),
                repair_clue: None,
                error_category: None,
                error_severity: ErrorSeverity::None,
                diff: vec![DiffSegment {
                    text: matched.clone(),
                    kind: DiffKind::Equal,
                }],
                open_criteria_results: vec![],
                model_answer: None,
                model_answer_origin: None,
            };
        }
        return GradeResult {
            passed: false,
            verdict: GradeVerdict::GrammarError,
            attempt_consumed: true,
            is_open_task: false,
            needs_self_check: false,
            self_assessed_only: false,
            expected_primary: expected_primary.clone(),
            matched_text: None,
            accent_only_issue: false,
            quebec_variant_used: false,
            register_note: None,
            reason: format!("Expected « {} ».", expected_primary),
            repair_clue: Some(
                "Listen to whether the voice rises (?) or falls (.) at the end.".into(),
            ),
            error_category: Some(exercise.default_error_category),
            error_severity: ErrorSeverity::Major,
            diff: vec![
                DiffSegment {
                    text: trimmed.to_string(),
                    kind: DiffKind::Wrong,
                },
                DiffSegment {
                    text: format!("→ {}", expected_primary),
                    kind: DiffKind::Missing,
                },
            ],
            open_criteria_results: vec![],
            model_answer: None,
            model_answer_origin: None,
        };
    }

    let norm_learner = normalize_french(learner_answer);
    let relative = matches!(
        exercise.pattern_group.as_str(),
        "transform_relative_explicative"
            | "indep_relative_explicative"
            | "indep_relative_determinative"
    );
    // Comma placement is the assessed skill here, including on accent-only matches.
    let normalize = |s: &str| {
        if relative {
            normalize_french(s)
                .replace(',', " , ")
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
        } else if exercise.effective_feature_tag() == "sound_pair" {
            normalize_for_match(&s.replace(['–', '—', '/', '-'], " "))
        } else if matches!(exercise.effective_feature_tag(), "dictation" | "listen_gap") {
            normalize_for_match(&listening_text(s))
        } else {
            normalize_for_match(s)
        }
    };
    let match_learner = normalize(learner_answer);

    if norm_learner.is_empty() {
        return GradeResult {
            passed: false,
            verdict: GradeVerdict::Empty,
            attempt_consumed: false,
            is_open_task: false,
            needs_self_check: false,
            self_assessed_only: false,
            expected_primary,
            matched_text: None,
            accent_only_issue: false,
            quebec_variant_used: false,
            register_note: None,
            reason: "Type your answer before checking.".into(),
            repair_clue: None,
            error_category: None,
            error_severity: ErrorSeverity::None,
            diff: vec![],
            open_criteria_results: vec![],
            model_answer: None,
            model_answer_origin: None,
        };
    }

    // 1. Exact accepted match (comma-optional, or full fill-in-the-blank sentence)
    if let Some(matched) = exercise.accepted.iter().find(|a| {
        normalize(a) == match_learner
            || full_sentence_candidate(exercise, a)
                .is_some_and(|full| normalize(&full) == match_learner)
    }) {
        return GradeResult {
            passed: true,
            verdict: GradeVerdict::Exact,
            attempt_consumed: true,
            is_open_task: false,
            needs_self_check: false,
            self_assessed_only: false,
            expected_primary,
            matched_text: Some(matched.clone()),
            accent_only_issue: false,
            quebec_variant_used: false,
            register_note: None,
            reason: "Exact match.".into(),
            repair_clue: None,
            error_category: None,
            error_severity: ErrorSeverity::None,
            diff: vec![],
            open_criteria_results: vec![],
            model_answer: None,
            model_answer_origin: None,
        };
    }

    // 2. Québec / spoken valid alternative match (comma-optional, or full sentence)
    let written = exercise.required_register.as_deref() == Some("written");
    let stripped_learner = strip_accents(&match_learner);
    if let Some(variant) = exercise.quebec_accepted.iter().find(|v| {
        let matches = |text: &str| {
            let normalized = normalize(text);
            normalized == match_learner
                || (written && strip_accents(&normalized) == stripped_learner)
        };
        matches(&v.text)
            || full_sentence_candidate(exercise, &v.text).is_some_and(|full| matches(&full))
    }) {
        if written {
            let clue = format!(
                "Natural spoken Québec form, but this item asks for the written standard ({}).",
                variant.register_note
            );
            return GradeResult {
                passed: false,
                verdict: GradeVerdict::UnmetRequestedForm,
                attempt_consumed: true,
                is_open_task: false,
                needs_self_check: false,
                self_assessed_only: false,
                expected_primary: expected_primary.clone(),
                matched_text: None,
                accent_only_issue: false,
                quebec_variant_used: true,
                register_note: Some(variant.register_note.clone()),
                reason: clue.clone(),
                repair_clue: Some(clue),
                error_category: Some(ErrorCategory::RegisterMismatch),
                error_severity: ErrorSeverity::Minor,
                diff: build_diff(&norm_learner, &expected_primary),
                open_criteria_results: vec![],
                model_answer: None,
                model_answer_origin: None,
            };
        }
        return GradeResult {
            passed: true,
            verdict: GradeVerdict::QuebecVariant,
            attempt_consumed: true,
            is_open_task: false,
            needs_self_check: false,
            self_assessed_only: false,
            expected_primary,
            matched_text: Some(variant.text.clone()),
            accent_only_issue: false,
            quebec_variant_used: true,
            register_note: Some(variant.register_note.clone()),
            reason: format!("Accepted Québec usage — {}", variant.register_note),
            repair_clue: None,
            error_category: None,
            error_severity: ErrorSeverity::None,
            diff: vec![],
            open_criteria_results: vec![],
            model_answer: None,
            model_answer_origin: None,
        };
    }

    // 3. Item-specific diagnostic rules (checked before accent-lenient fallback so explicit
    //    accent/spelling diagnostics like « lèvons » or « ou » vs « où » always fire)
    for rule in &exercise.diagnostics {
        let hit = rule.wrong_patterns.iter().any(|pat| {
            let p = normalize_for_match(pat);
            p == match_learner
                || (p.contains(' ') && match_learner.contains(&p))
                || full_sentence_candidate(exercise, pat)
                    .is_some_and(|full| normalize_for_match(&full) == match_learner)
        });
        if hit {
            let verdict = if rule.category == ErrorCategory::RegisterMismatch {
                GradeVerdict::UnmetRequestedForm
            } else {
                GradeVerdict::GrammarError
            };
            return GradeResult {
                passed: false,
                verdict,
                attempt_consumed: true,
                is_open_task: false,
                needs_self_check: false,
                self_assessed_only: false,
                expected_primary: expected_primary.clone(),
                matched_text: None,
                accent_only_issue: false,
                quebec_variant_used: false,
                register_note: None,
                reason: rule.reason.clone(),
                repair_clue: Some(rule.reason.clone()),
                error_category: Some(rule.category),
                error_severity: ErrorSeverity::Major,
                diff: build_diff(&norm_learner, &expected_primary),
                open_criteria_results: vec![],
                model_answer: None,
                model_answer_origin: None,
            };
        }
    }

    // 4. Accent-only difference check (fragment or full fill-in-the-blank sentence)
    let accent_match = exercise
        .accepted
        .iter()
        .find_map(|a| {
            if strip_accents(&normalize(a)) == stripped_learner {
                Some(a.clone())
            } else {
                full_sentence_candidate(exercise, a)
                    .filter(|full| strip_accents(&normalize(full)) == stripped_learner)
            }
        })
        .or_else(|| {
            exercise.quebec_accepted.iter().find_map(|v| {
                if strip_accents(&normalize(&v.text)) == stripped_learner {
                    Some(v.text.clone())
                } else {
                    full_sentence_candidate(exercise, &v.text)
                        .filter(|full| strip_accents(&normalize(full)) == stripped_learner)
                }
            })
        });

    if let Some(target_accented) = accent_match {
        let diff = build_diff(&norm_learner, &target_accented);
        return match exercise.accent_policy {
            AccentPolicy::LenientMinor => GradeResult {
                passed: true,
                verdict: GradeVerdict::MinorAccent,
                attempt_consumed: true,
                is_open_task: false,
                needs_self_check: false,
                self_assessed_only: false,
                expected_primary,
                matched_text: Some(target_accented.clone()),
                accent_only_issue: true,
                quebec_variant_used: false,
                register_note: None,
                reason: format!("Accepted — watch the accent: « {target_accented} »."),
                repair_clue: None,
                error_category: None,
                error_severity: ErrorSeverity::Minor,
                diff,
                open_criteria_results: vec![],
                model_answer: None,
                model_answer_origin: None,
            },
            AccentPolicy::StrictSpelling => {
                let clue = format!("Check the accent/spelling: « {target_accented} ».");
                GradeResult {
                    passed: false,
                    verdict: GradeVerdict::MinorAccent,
                    attempt_consumed: true,
                    is_open_task: false,
                    needs_self_check: false,
                    self_assessed_only: false,
                    expected_primary,
                    matched_text: None,
                    accent_only_issue: true,
                    quebec_variant_used: false,
                    register_note: None,
                    reason: clue.clone(),
                    repair_clue: Some(clue),
                    error_category: Some(exercise.default_error_category),
                    error_severity: ErrorSeverity::Minor,
                    diff,
                    open_criteria_results: vec![],
                    model_answer: None,
                    model_answer_origin: None,
                }
            }
        };
    }

    // 5. Generic French diagnostic fallbacks
    if let Some((reason, category)) =
        check_generic_french_diagnostics(&match_learner, &expected_primary)
    {
        let verdict = if category == ErrorCategory::RegisterMismatch {
            GradeVerdict::UnmetRequestedForm
        } else {
            GradeVerdict::GrammarError
        };
        return GradeResult {
            passed: false,
            verdict,
            attempt_consumed: true,
            is_open_task: false,
            needs_self_check: false,
            self_assessed_only: false,
            expected_primary: expected_primary.clone(),
            matched_text: None,
            accent_only_issue: false,
            quebec_variant_used: false,
            register_note: None,
            reason: reason.clone(),
            repair_clue: Some(reason),
            error_category: Some(category),
            error_severity: ErrorSeverity::Major,
            diff: build_diff(&norm_learner, &expected_primary),
            open_criteria_results: vec![],
            model_answer: None,
            model_answer_origin: None,
        };
    }

    // 6. Uncertain wording path for independent sentences with clause marker & target markers
    let time_matches = matches_required_time(&match_learner, &exercise.required_time_forms);
    let clause = if relative {
        let parts: Vec<_> = norm_learner.split(',').map(str::trim).collect();
        match parts.as_slice() {
            [subject, aside, predicate]
                if exercise.pattern_group == "indep_relative_explicative" =>
            {
                !subject.is_empty()
                    && predicate.split_whitespace().count() >= 2
                    && aside.split_whitespace().count() >= 3
                    && matches!(
                        aside.split_whitespace().next(),
                        Some("qui" | "où" | "dont" | "que")
                    )
            }
            [sentence] if exercise.pattern_group == "indep_relative_determinative" => sentence
                .split_once(" qui ")
                .is_some_and(|(_, tail)| tail.split_whitespace().count() >= 3),
            _ => false,
        }
    } else {
        has_french_clause_marker(&match_learner)
    };
    if time_matches
        && exercise.effective_task_type() == TaskType::IndependentSentence
        && match_learner.split_whitespace().count() >= 4
        && clause
        && !exercise.target_markers.is_empty()
    {
        let needed = exercise.target_markers.len().min(2);
        let hits = exercise
            .target_markers
            .iter()
            .filter(|m| contains_token_or_phrase(&stripped_learner, &strip_accents(m)))
            .count();
        if hits >= needed {
            let confirmed = self_check_passed == Some(true);
            return GradeResult {
                passed: confirmed,
                verdict: GradeVerdict::UncertainWording,
                attempt_consumed: true,
                is_open_task: false,
                needs_self_check: self_check_passed.is_none(),
                self_assessed_only: true,
                expected_primary: expected_primary.clone(),
                matched_text: if confirmed {
                    Some(learner_answer.trim().to_string())
                } else {
                    None
                },
                accent_only_issue: false,
                quebec_variant_used: false,
                register_note: None,
                reason: if confirmed {
                    "Self-checked as equivalent wording (no false failure logged).".into()
                } else {
                    "Your wording differs from the stored keys — compare with the model and confirm or rephrase.".into()
                },
                repair_clue: Some(
                    "Check your wording against the prompt or confirm if it expresses the same idea."
                        .into(),
                ),
                error_category: None,
                error_severity: ErrorSeverity::None,
                diff: vec![],
                open_criteria_results: vec![],
                model_answer: Some(expected_primary),
                model_answer_origin: Some(exercise.origin),
            };
        }
    }

    let fallback = if time_matches {
        format!("Compare with the expected form: « {expected_primary} ».")
    } else {
        format!("Check the requested time: « {expected_primary} ».")
    };
    GradeResult {
        passed: false,
        verdict: GradeVerdict::GrammarError,
        attempt_consumed: true,
        is_open_task: false,
        needs_self_check: false,
        self_assessed_only: false,
        expected_primary: expected_primary.clone(),
        matched_text: None,
        accent_only_issue: false,
        quebec_variant_used: false,
        register_note: None,
        reason: fallback,
        repair_clue: Some(if !time_matches {
            "Include the exact hour and minutes from the prompt.".into()
        } else {
            exercise
                .hint
                .clone()
                .unwrap_or_else(|| "Check the target pronoun/verb form and try again.".into())
        }),
        error_category: Some(if time_matches {
            exercise.default_error_category
        } else {
            ErrorCategory::LexicalGap
        }),
        error_severity: ErrorSeverity::Major,
        diff: build_diff(&norm_learner, &expected_primary),
        open_criteria_results: vec![],
        model_answer: None,
        model_answer_origin: None,
    }
}

pub fn evaluate_open_criteria(
    criteria: &[OpenCriterion],
    learner_answer: &str,
) -> Vec<OpenCriterionResult> {
    let raw = strip_accents(learner_answer);
    let has_clause_len = raw.split_whitespace().count() >= 4;
    // Punctuation must not be glued to a cue token: « chargée : » normalizes
    // to « chargee: » and would otherwise miss the adjective cue.
    let stripped = criterion_clean_text(&raw);
    criteria
        .iter()
        .map(|c| {
            let met = if !has_clause_len {
                false
            } else if c.required_any_tokens.is_empty() {
                !stripped.is_empty()
            } else {
                c.required_any_tokens.iter().any(|tok| {
                    contains_token_or_phrase(&stripped, &criterion_clean_text(&strip_accents(tok)))
                })
            };
            OpenCriterionResult {
                id: c.id.clone(),
                label: c.label.clone(),
                met,
            }
        })
        .collect()
}

pub fn grade_open_answer(
    exercise: &PracticeExercise,
    learner_answer: &str,
    self_check_passed: Option<bool>,
) -> GradeResult {
    let norm = normalize_french(learner_answer);
    if norm.is_empty() {
        return GradeResult {
            passed: false,
            verdict: GradeVerdict::Empty,
            attempt_consumed: false,
            is_open_task: true,
            needs_self_check: false,
            self_assessed_only: true,
            expected_primary: exercise.model_answer.clone().unwrap_or_default(),
            matched_text: None,
            accent_only_issue: false,
            quebec_variant_used: false,
            register_note: None,
            reason:
                "Write a short French response first, then compare with the criteria and model."
                    .into(),
            repair_clue: None,
            error_category: None,
            error_severity: ErrorSeverity::None,
            diff: vec![],
            open_criteria_results: vec![],
            model_answer: None,
            model_answer_origin: None,
        };
    }

    let criteria_results = evaluate_open_criteria(&exercise.open_criteria, learner_answer);
    let met_count = criteria_results.iter().filter(|c| c.met).count();
    let total = criteria_results.len();

    match self_check_passed {
        None => GradeResult {
            passed: false,
            verdict: GradeVerdict::NeedsSelfCheck,
            attempt_consumed: false,
            is_open_task: true,
            needs_self_check: true,
            self_assessed_only: true,
            expected_primary: exercise.model_answer.clone().unwrap_or_default(),
            matched_text: None,
            accent_only_issue: false,
            quebec_variant_used: false,
            register_note: None,
            reason: format!(
                "Criteria check: {met_count}/{total} cues detected. Compare with the model and confirm your self-check."
            ),
            repair_clue: None,
            error_category: None,
            error_severity: ErrorSeverity::None,
            diff: vec![],
            open_criteria_results: criteria_results,
            model_answer: exercise.model_answer.clone(),
            model_answer_origin: exercise.model_answer_origin,
        },
        Some(ok) => GradeResult {
            passed: ok,
            verdict: GradeVerdict::NeedsSelfCheck,
            attempt_consumed: true,
            is_open_task: true,
            needs_self_check: false,
            self_assessed_only: true,
            expected_primary: exercise.model_answer.clone().unwrap_or_default(),
            matched_text: if ok {
                Some(learner_answer.trim().to_string())
            } else {
                None
            },
            accent_only_issue: false,
            quebec_variant_used: false,
            register_note: None,
            reason: if ok {
                "Open task completed by self-assessment.".into()
            } else {
                "Logged for another try — adjust your response and re-check.".into()
            },
            repair_clue: None,
            error_category: if ok {
                None
            } else {
                Some(exercise.default_error_category)
            },
            error_severity: if ok {
                ErrorSeverity::None
            } else {
                ErrorSeverity::Minor
            },
            diff: vec![],
            open_criteria_results: criteria_results,
            model_answer: exercise.model_answer.clone(),
            model_answer_origin: exercise.model_answer_origin,
        },
    }
}

/// Deterministic one-line grammar explanation for common adapted tasks where
/// the source workbook does not carry its own diagnostics.
pub fn answer_explanations(
    exercise: &PracticeExercise,
    expected: &str,
) -> Option<(&'static str, &'static str)> {
    let feature = exercise.feature_tag.as_deref().unwrap_or("").to_lowercase();
    let prompt = exercise.prompt.to_lowercase();
    let pattern = exercise.pattern_group.to_lowercase();
    let is_contraction = feature == "contraction"
        || prompt.contains("contraction")
        || pattern.contains("contraction");
    if is_contraction {
        let answer = expected.trim().trim_matches(|c: char| !c.is_alphabetic());
        return match answer.to_lowercase().as_str() {
            "du" => Some((
                "« de » + « le » contracts to « du » (masculine singular).",
                "« de » + « le » se contracte en « du » (masculin singulier).",
            )),
            "des" => Some((
                "« de » + « les » contracts to « des » (plural).",
                "« de » + « les » se contracte en « des » (pluriel).",
            )),
            "au" => Some((
                "« à » + « le » contracts to « au » (masculine singular).",
                "« à » + « le » se contracte en « au » (masculin singulier).",
            )),
            "aux" => Some((
                "« à » + « les » contracts to « aux » (plural).",
                "« à » + « les » se contracte en « aux » (pluriel).",
            )),
            _ => None,
        };
    }
    None
}

pub fn answer_explanation(exercise: &PracticeExercise, expected: &str) -> Option<String> {
    answer_explanations(exercise, expected).map(|(en, _)| en.into())
}

pub fn grade_answer(
    exercise: &PracticeExercise,
    learner_answer: &str,
    self_check_passed: Option<bool>,
) -> GradeResult {
    if !exercise.open_criteria.is_empty()
        || (exercise.kind == crate::practice::ExerciseKind::TimetableTask
            && exercise.accepted.is_empty())
    {
        grade_open_answer(exercise, learner_answer, self_check_passed)
    } else {
        grade_closed_answer_with_self_check(exercise, learner_answer, self_check_passed)
    }
}

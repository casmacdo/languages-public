function activityHtml(raw, title, source) {
  const text = String(raw || "");
  const lines = text.replace(/\r/g, "").split("\n");
  const fr = s => glossifyText(s, {sourceRef:source, context:s});
  const html = [];
  let paragraph = [], list = "";
  function flush() {
    if (paragraph.length) {
      const tag = list ? "li" : "p";
      html.push(`<${tag}>${fr(paragraph.join(" "))}</${tag}>`);
      paragraph = [];
    }
  }
  function endBlock() {
    flush();
    if (list) html.push(`</${list}>`);
    list = "";
  }
  function goalColumn(label, parts) {
    const items = [];
    for (const part of parts) {
      const value = part.trim();
      if (!value) continue;
      if (/^•/.test(value) || !items.length) items.push(value.replace(/^•\s*/, ""));
      else items[items.length - 1] += " " + value;
    }
    return `<div><h4>${escapeHtml(label.replace(/\s*:$/, ""))}</h4><ul>${items.map(t => `<li>${fr(t)}</li>`).join("")}</ul></div>`;
  }
  for (let i = 0; i < lines.length; i++) {
    const line = lines[i];
    const s = line.trim().replace(/^uu(?=Documents? authentiques?)/i, "");
    if (!s) { endBlock(); continue; }
    if (i === 0 && s === title.trim()) continue;
    if (/^(?:page \d+|Francium \d{4}\s+CECRL.*|Bureau de valorisation de|la langue française et|de la Francophonie|ACTIVITÉ\s{5,}.+)$/i.test(s) ||
        (/^ {80,}\S/.test(line) && (/^(Module|\d+)$/.test(s) || /^\s*Objectifs? communicatifs?/i.test(lines[i+1] || "")))) continue;
    const goals = line.match(/^\s*(Objectifs? communicatifs?\s*:)\s+(Objectifs? linguistiques?\s*:)\s*$/i);
    if (goals) {
      endBlock();
      // Keep original column positions until each wrapped bullet has been reassembled.
      const split = line.indexOf(goals[2]);
      const rows = [];
      while (lines[i+1]?.trim() && !/^\s*(?:Déroulement|(?:uu)?Documents?|Tâche)/i.test(lines[i+1])) rows.push(lines[++i]);
      html.push(`<div class="activity-goals">${goalColumn(goals[1], rows.map(r => r.slice(0,split)))}${goalColumn(goals[2], rows.map(r => r.slice(split)))}</div>`);
      continue;
    }
    if (/^(?:Tâche(?: \d+)?|Travail personnel .+|Déroulement de l’activité|Documents? authentiques?|Exemples?)\s*:$/i.test(s)) {
      endBlock();
      html.push(`<h4>${escapeHtml(s.replace(/\s*:$/, ""))}</h4>`);
      continue;
    }
    if (/^(Tâche|Travail personnel).*:\s*$/i.test(lines[i-1]?.trim() || "")) {
      endBlock();
      html.push(`<h3>${fr(s)}</h3>`);
      continue;
    }
    const marker = s.match(/^(?:(\d+)\)|•|––|–)\s+(.+)/);
    if (marker) {
      const type = marker[1] ? "ol" : "ul";
      if (list !== type) {
        endBlock();
        list = type;
        html.push(marker[1] ? `<ol start="${Number(marker[1])}">` : "<ul>");
      } else flush();
      paragraph.push(marker[2]);
    } else paragraph.push(s);
  }
  endBlock();
  return `<div class="activity-flow" lang="fr">${html.join("")}
    <details class="lesson-note"><summary>Texte extrait original</summary><pre>${escapeHtml(text)}</pre></details></div>`;
}

function guideHtmlFor(it, text) {
  return it.sequence_id?.startsWith("seq_francium_") ? activityHtml(text, "", it.provenance?.source_ref) : escapeHtml(text);
}

async function openSourceItem(seqId, itemId) {
  const current = decision;
  const res = await apiFetch(`/api/curriculum/sequence/${encodeURIComponent(seqId)}?item_id=${encodeURIComponent(itemId)}`);
  const data = res.ok ? await res.json() : null;
  if (decision !== current) return;
  const it = data?.items?.find(item => item.id === itemId && item.sequence_id === seqId);
  if (!it) {
    endDecision(false);
    await loadPracticeHome();
    return goHome();
  }
  $("seq-title").textContent = data.sequence.title;
  $("seq-band-badge").textContent = `${data.sequence.cefr_band} / ${data.sequence.qc_level.toUpperCase()}`;
  $("seq-overlay").textContent = data.sequence.scenario_overlay_en || "";
  $("btn-close-seq").textContent = uiLang === "fr" ? "Retour" : "Back";
  $("seq-items-list").replaceChildren(sourceCard(it));
  $("sequence-runner").showModal();
  startedDecision();
}

function sourceCard(it) {
    const card = document.createElement("div");
    card.className = "activity-sheet";
    const francium = it.sequence_id?.startsWith("seq_francium_");
    const skills = {CO:"Listening", PO:"Speaking", CE:"Reading", PE:"Writing"};
    const objectives = francium ? Array.from(it.activity_payload.matchAll(/\((CO|PO|CE|PE|CÉ|PÉ)\s+[A-C]?\d/gu),
      m => skills[m[1].replace("É", "E")]) : [];
    const modality = objectives.length ? [...new Set(objectives)].join(" + ") : skills[it.skill_modality] || it.skill_modality;
    const body = francium ? activityHtml(it.activity_payload, it.title, it.provenance?.source_ref)
      : `<pre style="white-space:pre-wrap;font:inherit;">${escapeHtml(it.activity_payload)}</pre>`;
    const guideHtml = it.guide_unlocked && it.guide_payload
      ? `<div class="guide-box"><strong>Teacher Guide</strong>${guideHtmlFor(it, it.guide_payload)}</div>`
      : `<div class="locked-box">Teacher Guide locked until you submit an attempt.</div>`;
    card.innerHTML = `
      <div class="meta-row">
        <strong class="path-step">${escapeHtml(it.title.replace(/\s*:$/, ""))}</strong>
        <span class="lesson-note">${escapeHtml(modality)} · ${it.scoring_mode === "fixed_answer" ? "Answer check" : "Compare with guide"}</span>
      </div>
      ${body}
      ${francium ? `<p class="lesson-note">Francium · UdeM français, Université de Montréal · CC BY-NC-SA 4.0</p>` : ""}
      <label for="resp-${escapeHtml(it.id)}"><strong>Your response</strong></label>
      <textarea id="resp-${escapeHtml(it.id)}" class="field" placeholder="Write your response or notes before unlocking the Guide..."></textarea>
      <div style="margin-top:0.45rem;display:flex;gap:0.5rem;">
        <button class="btn primary">Submit Attempt</button>
      </div>
      <div id="guide-slot-${escapeHtml(it.id)}">${guideHtml}</div>
    `;
    const submit = card.querySelector("button.primary");
    const input = card.querySelector("textarea");
    submit.disabled = true;
    input.oninput = () => { submit.disabled = !input.value.trim(); };
    submit.onclick = async () => {
      submit.disabled = input.readOnly = true;
      try {
        await submitAttempt(it);
        if (!card.isConnected) return;
        endDecision(true);
        submit.hidden = true;
        $("btn-close-seq").textContent = uiLang === "fr" ? "Continuer" : "Continue";
        card.querySelector(".guide-box").scrollIntoView({block:"nearest"});
      } catch {
        submit.disabled = input.readOnly = false;
        submit.textContent = uiLang === "fr" ? "Réessayer" : "Try again";
      }
    };
    return card;
}

async function submitAttempt(it) {
  const itemId = it.id;
  const txt = $(`resp-${itemId}`).value;
  const res = await apiFetch("/api/curriculum/attempt", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ task_item_id: itemId, response_text: txt }),
  });
  if (!res.ok) throw new Error("Task not saved");
  const data = await res.json();
  const slot = $(`guide-slot-${itemId}`);
  if (!slot) return;
  if (data.scoring_mode === "fixed_answer") {
    const ok = data.fixed_result?.is_correct;
    slot.innerHTML = `<div class="guide-box"><strong>${ok ? "Correct" : "Review Answer"}</strong> (FSRS grade ${data.fixed_result?.computed_grade})\n${guideHtmlFor(it, data.guide_payload || "")}</div>`;
  } else {
    const rep = data.evaluation?.deterministic_report;
    const notes = rep && rep.notes?.length ? `<div style="color:var(--amber);margin-bottom:0.4rem;">Checks: ${escapeHtml(rep.notes.join(" | "))}</div>` : "";
    slot.innerHTML = `<div class="guide-box">${notes}<strong>UdeM Guide (Unlocked):</strong>\n${guideHtmlFor(it, data.evaluation?.guide_payload || "No guide text")}</div>`;
  }
};

$("btn-mp-save").addEventListener("click", async () => {
  const res = await apiFetch("/api/missed-phrases", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({
      french_phrase: $("mp-fr").value,
      english_gloss: $("mp-en").value,
      qc_level: $("band-select").value,
      source_ref: $("mp-src").value,
    }),
  });
  if (res.ok) {
    $("mp-fr").value = "";
    $("mp-en").value = "";
    $("mp-status").textContent = "Saved verbatim phrase.";
    await renderListenPhrases();
  } else {
    $("mp-status").textContent = `Rejected: ${await res.text()}`;
  }
});


function objectiveRowHtml(o) {
  const mastery = Math.round((o.mastery_probability || 0) * 100);
  const lexical = o.kind === "lexeme" || o.kind === "expression";
  const linked = Number(o.learner_evidence?.linked_skills_with_results || 0);
  const evidence = lexical
    ? (uiLang === "fr" ? `Aucune preuve directe · ${linked} compétence${linked === 1 ? "" : "s"} liée${linked === 1 ? "" : "s"}`
      : `No direct evidence · ${linked} linked skill${linked === 1 ? "" : "s"}`)
    : `${mastery}%`;
  const blocked = (o.blocked_by || []).length || o.blocked_by_count || 0;
  const freq = o.frequency_per_million != null ? ` · ${Number(o.frequency_per_million).toFixed(1)}/M` : "";
  const p = o.provenance || {};
  const record = o.provenance_id ? curriculumProvenance.get(o.provenance_id) : null;
  const sourceRef = o.source_ref || p.source_ref || "";
  const attribution = p.attribution || record?.attribution || "";
  const provenance = [sourceRef, attribution].filter(Boolean).map(escapeHtml).join(" · ");
  return `<div class="objective-row" data-objective-id="${escapeHtml(o.id)}" style="padding:0.45rem 0;border-top:1px solid var(--border);">
    <div style="display:flex;flex-wrap:wrap;gap:0.35rem;align-items:center;">
      <strong>${escapeHtml(o.title)}</strong>
      <span class="badge">${escapeHtml(objectiveKindLabel(o.kind))}</span>
      <span class="badge">${escapeHtml(String(o.qc_level || "").toUpperCase())}</span>
      <span class="badge">${escapeHtml(objectiveStatusLabel(o.status))} · ${escapeHtml(evidence)}</span>
      <span class="lesson-note" style="margin:0;">Priority ${Number(o.priority_score || 0).toFixed(2)}${freq}${blocked ? ` · ${blocked} prerequisite${blocked === 1 ? "" : "s"} pending` : ""}</span>
    </div>
    ${o.description_en ? `<div class="lesson-note" style="margin-top:0.1rem;">${escapeHtml(o.description_en)}</div>` : ""}
    ${provenance ? `<div class="lesson-note" style="margin-top:0.1rem;">${provenance}</div>` : ""}
  </div>`;
}

function objectiveKindOrder(kind) {
  return ({ competency: 1, situation: 2, communicative_function: 3, expression: 4, discourse: 5, grammar: 6, lexeme: 7, theme: 8, pronunciation: 9, orthography: 10, sociocultural: 11 })[kind] || 99;
}

function qcBandLabel(qc) {
  return ({ qc1: "A1", qc2: "A1", qc3: "A2", qc4: "A2", qc5: "B1", qc6: "B1", qc7: "B2", qc8: "B2", qc9: "C1", qc10: "C1", qc11: "C2", qc12: "C2" })[String(qc || "").toLowerCase()] || "";
}

function mapKindHtml(items, openKinds) {
  const byKind = new Map();
  items.forEach((o) => {
    if (!byKind.has(o.kind)) byKind.set(o.kind, []);
    byKind.get(o.kind).push(o);
  });
  return [...byKind.entries()]
    .sort((a, b) => objectiveKindOrder(a[0]) - objectiveKindOrder(b[0]))
    .map(([kind, group]) => `<details class="objective-kind"${openKinds ? " open" : ""} style="margin-top:0.4rem;">
      <summary style="cursor:pointer;"><strong>${escapeHtml(objectiveKindLabel(kind))}</strong> <span class="badge">${group.length}</span></summary>
      <div style="margin-top:0.35rem;">${group.map(objectiveRowHtml).join("")}</div>
    </details>`).join("");
}

function objectivePageHtml(items, page) {
  const pageSize = 10;
  const sorted = items.slice().sort((a, b) =>
    objectiveKindOrder(a.kind) - objectiveKindOrder(b.kind) ||
    Number(b.priority_score || 0) - Number(a.priority_score || 0) ||
    String(a.title || "").localeCompare(String(b.title || "")));
  const pages = Math.max(1, Math.ceil(sorted.length / pageSize));
  const current = Math.min(Math.max(1, page), pages);
  const startIdx = (current - 1) * pageSize;
  const slice = sorted.slice(startIdx, startIdx + pageSize);
  const start = sorted.length ? startIdx + 1 : 0;
  const end = Math.min(sorted.length, startIdx + pageSize);
  return `<div class="objective-page-meta">Showing ${start}–${end} of ${sorted.length} objectives · Page ${current} of ${pages}</div>
    <div>${slice.map(objectiveRowHtml).join("")}</div>
    <div class="pagination" role="navigation" aria-label="Curriculum map pages">
      <button type="button" class="btn" data-page-step="-1" ${current <= 1 ? "disabled" : ""}>‹ Prev</button>
      <span class="badge">Page ${current} / ${pages}</span>
      <button type="button" class="btn" data-page-step="1" ${current >= pages ? "disabled" : ""}>Next ›</button>
    </div>`;
}

function renderPagedObjectives(body, items) {
  let page = 1;
  const pages = Math.max(1, Math.ceil(items.length / 10));
  const draw = () => {
    body.innerHTML = objectivePageHtml(items, page);
    body.querySelectorAll("[data-page-step]").forEach((btn) => {
      btn.onclick = () => {
        page = Math.min(pages, Math.max(1, page + Number(btn.dataset.pageStep)));
        draw();
      };
    });
  };
  draw();
}

let curriculumProvenance = new Map();
let knowledgeMapGraph = null;
let knowledgeSelectedSkillId = null;

function knowledgeQcNumber(qc) {
  const n = Number(String(qc || "").replace(/^qc/i, ""));
  return Number.isFinite(n) ? n : 99;
}

function knowledgeStatusLabel(status) {
  return ({
    mastered: uiT("status_verified", "Verified"),
    advanced: uiT("status_advanced", "Advanced"),
    in_progress: uiT("status_in_progress", "In progress"),
    available: uiT("status_not_started", "Not started"),
    locked: uiT("status_locked", "Locked"),
    skipped: uiT("status_skipped", "Skipped"),
  })[status] || status;
}

function knowledgeObjectiveFor(skillId) {
  const fromHome = pState.home?.curriculum_graph?.skill_objectives?.[skillId];
  if (fromHome) return fromHome;
  const objectives = knowledgeMapGraph?.objectives || [];
  return objectives.find((o) => o.id === `skill.${skillId}` || o.id === skillId) || null;
}

function knowledgeStatusFor(skill) {
  if (skill.verified_mastery || skill.status === "mastered") return "mastered";
  if (skill.advanced) return "advanced";
  if (skill.status === "skipped") return "skipped";
  if (skill.status === "in_progress") return "in_progress";
  const obj = knowledgeObjectiveFor(skill.id);
  if (obj?.status === "locked") return "locked";
  if (obj?.status === "in_progress") return "in_progress";
  if (obj?.status === "mastered") return "mastered";
  return "available";
}

function knowledgeWeakLabel(category) {
  const fr = {
    verb_conjugation: "conjugaison",
    lexical_gap: "vocabulaire",
    negation_structure: "négation",
    gender_agreement: "genre",
    number_agreement: "nombre",
    register_mismatch: "registre tu/vous",
    listening_segmentation: "écoute",
    word_order: "ordre des mots",
    pronoun_placement: "pronoms",
    article_partitive: "articles",
  };
  const en = {
    verb_conjugation: "verb conjugation",
    lexical_gap: "vocabulary",
    negation_structure: "negation",
    gender_agreement: "gender",
    number_agreement: "number",
    register_mismatch: "tu/vous register",
    listening_segmentation: "listening",
    word_order: "word order",
    pronoun_placement: "pronouns",
    article_partitive: "articles",
  };
  const labels = uiLang === "fr" ? fr : en;
  return labels[category] || String(category || "").replaceAll("_", " ");
}

function recurringWeakBySkill() {
  const out = new Map();
  const rows = Array.isArray(pState.home?.recurring_misses)
    ? pState.home.recurring_misses
    : (pState.home?.recurring ? [pState.home.recurring] : []);
  for (const row of rows) {
    if (!row?.skill_id) continue;
    const missed = Number(row.missed_sets || 0);
    const cur = out.get(row.skill_id) || { missedSets: 0, categories: [] };
    if (missed > cur.missedSets) cur.missedSets = missed;
    if (row.error_category && !cur.categories.includes(row.error_category)) {
      cur.categories.push(row.error_category);
    }
    out.set(row.skill_id, cur);
  }
  return out;
}

function practiceTargetsConfig(h) {
  const t = h?.practice_targets || {};
  const streak = h?.retrieval_streak || {};
  const ratio = Number(t.advancement_unaided_ratio ?? 0.8);
  const minSentences = Number(t.advancement_min_independent_sentences ?? 2);
  const weeklyTarget = Math.max(1, Number(t.weekly_retrieval_days_target ?? 4));
  const daysLast7 = Math.max(0, Number(t.retrieval_days_last_7 ?? streak.days_last_7 ?? 0));
  const todayDone = Boolean(t.today_retrieval_done ?? (
    Boolean(streak.last_day) && streak.last_day === h?.plan_date
  ));
  return { ratio, minSentences, weeklyTarget, daysLast7, todayDone };
}

function advancementRuleText(h, sk) {
  const cfg = practiceTargetsConfig(h);
  const pct = Math.round(cfg.ratio * 100);
  const fr = uiLang === "fr";
  if (sk?.verified_mastery || sk?.status === "mastered") {
    return uiT("advance_verified", "Maintain with due recalls");
  }
  if (sk?.advanced) {
    return fr
      ? `Maîtrise à confirmer : ${cfg.minSentences} phrases autonomes sans aide`
      : `Mastery pending: ${cfg.minSentences} independent sentences unaided`;
  }
  const rule = fr
    ? `${pct} % sans aide + ${cfg.minSentences} phrases autonomes`
    : `${pct}% unaided + ${cfg.minSentences} independent sentences`;
  if (sk?.last_set_total > 1) {
    return fr
      ? `${rule} · dernière série ${sk.last_independent_score}/${sk.last_set_total}`
      : `${rule} · last set ${sk.last_independent_score}/${sk.last_set_total}`;
  }
  return rule;
}

function knowledgeAdvanceLine(sk) {
  const rule = advancementRuleText(pState.home, sk);
  if (sk?.verified_mastery || sk?.status === "mastered" || sk?.advanced) return rule;
  return `${uiT("advance_to", "To advance")}: ${rule}`;
}

function practiceTodayText(h, next, cfg) {
  const fr = uiLang === "fr";
  if (next.choice === "resume") {
    const activeSet = h.active_runner.set;
    const total = (activeSet.slots || []).length;
    const q = Math.min((activeSet.current_idx || 0) + 1, Math.max(1, total));
    return fr
      ? `Terminer la série en cours (${q}/${total})`
      : `Finish current set (Q${q} of ${total})`;
  }
  if (next.choice === "warmup") return fr ? "Un court échauffement" : "One short warm-up";
  if (warmupDone(h)) return fr ? "Échauffement terminé" : "Warm-up done";
  if (cfg.todayDone) return fr ? "Rappel fait" : "Recall done";
  return next.label;
}

function renderPracticeTargets(h, next, curSk) {
  const box = $("ph-targets");
  if (!box) return;
  const todayEl = $("ph-target-today");
  const weekEl = $("ph-target-week");
  const advanceEl = $("ph-target-advance");
  if (!todayEl || !weekEl || !advanceEl) return;
  const cfg = practiceTargetsConfig(h);
  const fr = uiLang === "fr";
  todayEl.innerHTML = `<strong>${escapeHtml(uiT("target_today", "Today"))}</strong> ${escapeHtml(practiceTodayText(h, next, cfg))}`;
  const weekText = fr
    ? `${cfg.daysLast7}/${cfg.weeklyTarget} jours de rappel`
    : `${cfg.daysLast7}/${cfg.weeklyTarget} retrieval days`;
  weekEl.innerHTML = `<strong>${escapeHtml(uiT("target_last7", "Last 7 days"))}</strong> ${escapeHtml(weekText)}`;
  weekEl.classList.toggle("target-done", cfg.daysLast7 >= cfg.weeklyTarget);
  weekEl.title = fr
    ? `${cfg.daysLast7} jours de rappel sur les 7 derniers · objectif ${cfg.weeklyTarget}+`
    : `${cfg.daysLast7} retrieval days in the last 7 · target ${cfg.weeklyTarget}+`;
  advanceEl.innerHTML = `<strong>${escapeHtml(uiT("target_advance", "To advance"))}</strong> ${escapeHtml(advancementRuleText(h, curSk))}`;
}

function knowledgeDetailHtml(skillId) {
  const skills = pState.home?.skills || [];
  const sk = skills.find((s) => s.id === skillId);
  if (!sk) {
    return uiT("knowledge_pick_hint", "Select a node to see what you know and what comes next.");
  }
  const status = knowledgeStatusFor(sk);
  const obj = knowledgeObjectiveFor(sk.id);
  const recommendedId = pState.home?.curriculum_graph?.recommended_skill_id || "";
  const currentId = pState.home?.current_skill_id || pState.home?.learning_path?.current_skill_id || "";
  const weak = recurringWeakBySkill().get(sk.id);
  const mastery = Math.round(Number(obj?.mastery_probability ?? (status === "mastered" ? 0.95 : status === "advanced" ? 0.72 : 0)) * 100);
  const objectiveLine = obj?.title && obj.title !== sk.title ? `${uiT("objective", "Objective")}: ${escapeHtml(obj.title)} · ` : "";
  const nextBadge = sk.id === recommendedId
    ? `<span class="badge" style="border-color:var(--accent-2);color:#8a4b20;">${escapeHtml(uiT("next_up", "Next up"))}</span>` : "";
  const currentBadge = sk.id === currentId && sk.id !== recommendedId
    ? `<span class="badge">${escapeHtml(uiT("current_skill", "Current"))}</span>` : "";
  const weakBadge = weak
    ? `<span class="badge" style="border-color:#a54138;color:#7c2c26;">${escapeHtml(uiT("needs_review", "Needs review"))} · ${weak.missedSets} ${escapeHtml(uiT("sets_short", "sets"))}</span>` : "";
  const weakLine = weak
    ? `<div class="lesson-note" style="margin-top:0.2rem;color:#7c2c26;">${escapeHtml(uiT("weak_point", "Weak point"))}: ${escapeHtml(weak.categories.map(knowledgeWeakLabel).slice(0, 2).join(" · ") || uiT("needs_review", "Needs review"))} · ${weak.missedSets} ${escapeHtml(uiT("sets_short", "sets"))}</div>` : "";
  const advanceLine = `<div class="lesson-note" style="margin-top:0.2rem;">${escapeHtml(knowledgeAdvanceLine(sk))}</div>`;
  return `<div class="meta-row" style="flex-wrap:wrap;gap:0.35rem;align-items:center;">
      <strong>${escapeHtml(sk.title)}</strong>
      <span class="badge">${escapeHtml(sk.cefr_band || "")} / ${escapeHtml(String(sk.qc_level || "").toUpperCase())}</span>
      <span class="badge">${escapeHtml(knowledgeStatusLabel(status))}</span>
      ${nextBadge}${currentBadge}${weakBadge}
    </div>
    <div class="lesson-note" style="margin-top:0.25rem;">${objectiveLine}${mastery}% ${uiT("mastery", "mastery")}${sk.exercise_count ? ` · ${sk.exercise_count} ${uiT("exercises", "exercises")}` : ""}</div>
    ${weakLine}
    ${advanceLine}`;
}

function renderKnowledgeMap(graph) {
  knowledgeMapGraph = graph || knowledgeMapGraph;
  const card = $("knowledge-map-card");
  if (!card) return;
  const skills = (pState.home?.skills || []).slice();
  if (!skills.length) {
    card.hidden = true;
    return;
  }
  card.hidden = false;
  const cx = 190, cy = 168;
  const levels = [...new Set(skills.map((s) => s.qc_level || "qc3"))]
    .sort((a, b) => knowledgeQcNumber(a) - knowledgeQcNumber(b));
  const activeQc = $("band-select")?.value || pState.home?.profile?.active_qc_level || "";
  const currentId = pState.home?.current_skill_id || pState.home?.learning_path?.current_skill_id || "";
  const recommendedId = pState.home?.curriculum_graph?.recommended_skill_id || "";
  const weakBySkill = recurringWeakBySkill();
  const weakCount = skills.filter((sk) => weakBySkill.has(sk.id)).length;
  const maxRadius = 124;
  const minRadius = 48;
  const radiusFor = (qc) => {
    const i = levels.indexOf(qc);
    if (levels.length <= 1) return 86;
    return minRadius + (i * (maxRadius - minRadius)) / (levels.length - 1);
  };
  const positions = new Map();
  const levelBuckets = new Map();
  skills.forEach((sk) => {
    const qc = sk.qc_level || "qc3";
    if (!levelBuckets.has(qc)) levelBuckets.set(qc, []);
    levelBuckets.get(qc).push(sk);
  });
  levels.forEach((qc, li) => {
    const items = levelBuckets.get(qc).slice().sort((a, b) =>
      (a.episode || 0) - (b.episode || 0) ||
      (a.order_in_episode || 0) - (b.order_in_episode || 0) ||
      String(a.id).localeCompare(String(b.id)));
    const r = radiusFor(qc);
    items.forEach((sk, i) => {
      const angle = -Math.PI / 2 + (i * 2 * Math.PI) / Math.max(1, items.length) + (li % 2 ? Math.PI / Math.max(1, items.length) : 0);
      positions.set(sk.id, { x: cx + r * Math.cos(angle), y: cy + r * Math.sin(angle), qc });
    });
  });
  const edges = [];
  const byEpisode = new Map();
  skills.forEach((sk) => {
    const key = `${sk.cefr_band || ""}:${sk.episode || 0}`;
    if (!byEpisode.has(key)) byEpisode.set(key, []);
    byEpisode.get(key).push(sk);
  });
  byEpisode.forEach((items) => {
    items.sort((a, b) => (a.order_in_episode || 0) - (b.order_in_episode || 0) || String(a.id).localeCompare(String(b.id)));
    for (let i = 1; i < items.length; i += 1) {
      const a = positions.get(items[i - 1].id);
      const b = positions.get(items[i].id);
      if (!a || !b) continue;
      const active = items.some((sk) => sk.id === currentId || sk.id === recommendedId);
      edges.push(`<line class="knowledge-edge${active ? " active" : ""}" x1="${a.x.toFixed(1)}" y1="${a.y.toFixed(1)}" x2="${b.x.toFixed(1)}" y2="${b.y.toFixed(1)}"/>`);
    }
  });
  const orbits = levels.map((qc) => {
    const r = radiusFor(qc);
    return `<circle class="knowledge-orbit${qc === activeQc ? " active" : ""}" cx="${cx}" cy="${cy}" r="${r.toFixed(1)}"/>`;
  }).join("");
  const labelFontSize = 7;
  const labelCanvas = document.createElement("canvas");
  const labelCtx = labelCanvas.getContext("2d");
  const labelFontFamily = getComputedStyle(document.body).fontFamily || "system-ui, sans-serif";
  const measureLabel = (text) => {
    const value = String(text || "");
    if (!labelCtx) return value.length * labelFontSize * 0.58;
    labelCtx.font = `700 ${labelFontSize}px ${labelFontFamily}`;
    return Math.ceil(labelCtx.measureText(value).width * 10) / 10;
  };
  const wrapLabelLines = (text) => {
    const words = String(text || "").split(/\s+/).filter(Boolean);
    if (words.length <= 1) return words.length ? [words[0]] : [""];
    const lines = [""];
    words.forEach((word) => {
      const idx = lines.length - 1;
      const candidate = lines[idx] ? `${lines[idx]} ${word}` : word;
      if (lines[idx] && candidate.length > 13 && lines.length < 2) lines.push(word);
      else lines[idx] = candidate;
    });
    return lines;
  };
  const shortNodes = skills.map((sk) => {
    const pos = positions.get(sk.id);
    if (!pos) return null;
    const isCurrent = sk.id === currentId;
    const isRecommended = sk.id === recommendedId;
    const isWeak = weakBySkill.has(sk.id);
    const r = isCurrent || isRecommended ? 7.2 : isWeak ? 6.1 : 5.5;
    return { sk, pos, isCurrent, isRecommended, isWeak, r };
  }).filter(Boolean);
  const blockers = shortNodes.map((n) => ({ x: n.pos.x, y: n.pos.y, r: n.r + 1.6 }));
  blockers.push({ x: cx, y: cy, r: 28.2 });
  const placedLabelRects = [];
  const rectCircleOverlap = (rect, circle) => {
    const nx = Math.max(rect.x, Math.min(circle.x, rect.x + rect.w));
    const ny = Math.max(rect.y, Math.min(circle.y, rect.y + rect.h));
    const dx = circle.x - nx;
    const dy = circle.y - ny;
    const d2 = dx * dx + dy * dy;
    if (d2 >= circle.r * circle.r) return 0;
    return circle.r - Math.sqrt(d2);
  };
  const rectsOverlap = (a, b) => {
    const ix = Math.min(a.x + a.w, b.x + b.w) - Math.max(a.x, b.x);
    const iy = Math.min(a.y + a.h, b.y + b.h) - Math.max(a.y, b.y);
    return ix > 0 && iy > 0 ? ix * iy : 0;
  };
  const candidateLabelSpecs = (lines, pos, r) => {
    const width = Math.max(...lines.map(measureLabel));
    const lineHeight = labelFontSize + 1.1;
    const height = lines.length === 1 ? labelFontSize + 1.8 : lineHeight * 2 + 0.8;
    const specs = [];
    [2.6, 8, 14, 20, 28, 38, 50, 64].forEach((gap) => {
      const shifts = [0, -6, 6, -12, 12, -18, 18, -26, 26];
      if (gap >= 14) shifts.push(-34, 34);
      shifts.forEach((shift) => {
        const ySide = pos.y - height / 2 + shift;
        const xVert = pos.x - width / 2 + shift;
        specs.push(
          { x: pos.x + r + gap, y: ySide, w: width, h: height, anchor: "start", textX: pos.x + r + gap, lineY: ySide + labelFontSize, gap },
          { x: pos.x - r - gap - width, y: ySide, w: width, h: height, anchor: "end", textX: pos.x - r - gap, lineY: ySide + labelFontSize, gap },
          { x: xVert, y: pos.y - r - gap - height, w: width, h: height, anchor: "middle", textX: pos.x + shift, lineY: pos.y - r - gap - height + labelFontSize, gap },
          { x: xVert, y: pos.y + r + gap, w: width, h: height, anchor: "middle", textX: pos.x + shift, lineY: pos.y + r + gap + labelFontSize, gap },
        );
      });
    });
    return specs;
  };
  const scoreLabelCandidate = (cand, lineCount) => {
    let score = (lineCount - 1) * 1.5 + Math.max(0, cand.gap - 2.6) * 0.08;
    const margin = 2;
    if (cand.x < margin) score += 200 + (margin - cand.x) * 20;
    if (cand.y < margin) score += 200 + (margin - cand.y) * 20;
    if (cand.x + cand.w > 380 - margin) score += 200 + (cand.x + cand.w - (380 - margin)) * 20;
    if (cand.y + cand.h > 336 - margin) score += 200 + (cand.y + cand.h - (336 - margin)) * 20;
    blockers.forEach((circle) => {
      const hit = rectCircleOverlap(cand, circle);
      if (hit > 0) score += 80 + hit * 40;
    });
    placedLabelRects.forEach((other) => {
      const inflated = { x: other.x - 1.4, y: other.y - 1.4, w: other.w + 2.8, h: other.h + 2.8 };
      const hit = rectsOverlap(cand, inflated);
      if (hit > 0) score += 500 + hit * 20;
    });
    return score;
  };
  const placeLabel = (node, text, required) => {
    const options = [[text]];
    const wrapped = wrapLabelLines(text);
    if (wrapped.length > 1) options.push(wrapped);
    let best = null;
    options.forEach((lines) => {
      candidateLabelSpecs(lines, node.pos, node.r).forEach((cand) => {
        const score = scoreLabelCandidate(cand, lines.length);
        if (!best || score < best.score) best = { score, cand, lines };
      });
    });
    if (!best || (!required && best.score > 0.001)) return null;
    if (best.cand.gap > 3.5) {
      const b = best.cand;
      const tx = Math.max(b.x, Math.min(node.pos.x, b.x + b.w));
      const ty = Math.max(b.y, Math.min(node.pos.y, b.y + b.h));
      const dx = tx - node.pos.x;
      const dy = ty - node.pos.y;
      const len = Math.hypot(dx, dy) || 1;
      best.leader = {
        x1: node.pos.x + (dx / len) * (node.r + 1),
        y1: node.pos.y + (dy / len) * (node.r + 1),
        x2: tx,
        y2: ty,
      };
    }
    placedLabelRects.push({ x: best.cand.x, y: best.cand.y, w: best.cand.w, h: best.cand.h });
    return best;
  };
  const labelBySkill = new Map();
  const recommendedNode = shortNodes.find((n) => n.isRecommended);
  if (recommendedNode) {
    const text = String(recommendedNode.sk.short_label || recommendedNode.sk.title || "").slice(0, 22);
    const placed = placeLabel(recommendedNode, text, true);
    if (placed) labelBySkill.set(recommendedNode.sk.id, placed);
  }
  shortNodes.filter((n) => n.isCurrent && !n.isRecommended).forEach((node) => {
    const text = String(node.sk.short_label || node.sk.title || "").slice(0, 22);
    const placed = placeLabel(node, text, false);
    if (placed) labelBySkill.set(node.sk.id, placed);
  });
  const renderNodeLabel = (placed) => {
    if (!placed) return "";
    const { cand, lines } = placed;
    const lineHeight = labelFontSize + 1.1;
    const tspans = lines.map((line, idx) =>
      `<tspan x="${cand.textX.toFixed(1)}" y="${(cand.lineY + idx * lineHeight).toFixed(1)}">${escapeHtml(line)}</tspan>`
    ).join("");
    const leader = placed.leader
      ? `<line class="knowledge-label-leader" x1="${placed.leader.x1.toFixed(1)}" y1="${placed.leader.y1.toFixed(1)}" x2="${placed.leader.x2.toFixed(1)}" y2="${placed.leader.y2.toFixed(1)}"/>`
      : "";
    return `${leader}<text class="knowledge-node-label" text-anchor="${cand.anchor}" x="${cand.textX.toFixed(1)}" y="${cand.lineY.toFixed(1)}">${tspans}</text>`;
  };
  const nodeLayoutById = new Map(shortNodes.map((n) => [n.sk.id, n]));
  const nodes = skills.map((sk) => {
    const layout = nodeLayoutById.get(sk.id);
    if (!layout) return "";
    const pos = layout.pos;
    const status = knowledgeStatusFor(sk);
    const isCurrent = layout.isCurrent;
    const isRecommended = layout.isRecommended;
    const isWeak = layout.isWeak;
    const label = `${sk.title} · ${sk.cefr_band || ""} / ${String(sk.qc_level || "").toUpperCase()} · ${knowledgeStatusLabel(status)}${isRecommended ? ` · ${uiT("next_up", "Next up")}` : ""}${isWeak ? ` · ${uiT("needs_review", "Needs review")}` : ""}`;
    const r = layout.r;
    const selected = sk.id === knowledgeSelectedSkillId;
    const halo = isRecommended
      ? `<circle class="knowledge-halo" cx="${pos.x.toFixed(1)}" cy="${pos.y.toFixed(1)}" r="${(r + 2.8).toFixed(1)}"/>` : "";
    const nodeLabel = renderNodeLabel(labelBySkill.get(sk.id));
    return `<g class="knowledge-node k-${status}${isCurrent ? " k-current" : ""}${isRecommended ? " k-recommended" : ""}${isWeak ? " k-weak" : ""}${selected ? " k-selected" : ""}" tabindex="0" role="button" data-skill-id="${escapeHtml(sk.id)}" aria-label="${escapeHtml(label)}"><title>${escapeHtml(label)}</title>${halo}<circle cx="${pos.x.toFixed(1)}" cy="${pos.y.toFixed(1)}" r="${r}"/>${nodeLabel}</g>`;
  }).join("");
  const activeLabel = bandLabelFor(activeQc || levels[0]);
  const masteredCount = skills.filter((sk) => ["mastered", "advanced"].includes(knowledgeStatusFor(sk))).length;
  const statusCounts = { mastered: 0, advanced: 0, in_progress: 0, available: 0, locked: 0, skipped: 0 };
  skills.forEach((sk) => { const st = knowledgeStatusFor(sk); if (statusCounts[st] != null) statusCounts[st] += 1; });
  const bandSummaries = levels.map((qc) => {
    const items = levelBuckets.get(qc);
    const done = items.filter((sk) => knowledgeStatusFor(sk) === "mastered").length;
    const advanced = items.filter((sk) => knowledgeStatusFor(sk) === "advanced").length;
    const label = bandLabelFor(qc);
    const pct = Math.round(((done + advanced) / Math.max(1, items.length)) * 100);
    return `<div class="knowledge-band"${qc === activeQc ? ' style="border-color:var(--accent);"' : ""}>
      <div style="display:flex;justify-content:space-between;gap:0.3rem;"><strong>${escapeHtml(label)}</strong><span>${done} mastered${advanced ? ` · ${advanced} adv.` : ""} / ${items.length}</span></div>
      <div class="progress-track"><div class="progress-fill" style="width:${pct}%"></div></div>
    </div>`;
  }).join("");
  const selectedId = knowledgeSelectedSkillId || recommendedId || currentId || skills[0]?.id;
  const nextButton = recommendedId && skills.some((sk) => sk.id === recommendedId)
    ? `<button type="button" class="btn link knowledge-map-next" data-map-next="${escapeHtml(recommendedId)}">${escapeHtml(uiT("select_next_up", "Find suggested skill"))}</button>` : "";
  card.innerHTML = `<div class="meta-row" style="margin-bottom:0.25rem;gap:0.4rem;">
      <strong>${escapeHtml(uiT("knowledge_map_title", "Your knowledge map"))}</strong>
      <button class="btn link" id="map-return" type="button">↑ ${escapeHtml(uiT("back_to_task", "Back to my next step"))}</button>
    </div>
    <div class="lesson-note">${escapeHtml(uiT("knowledge_map_hint", "Select a skill to see your progress. Inner rings are earlier levels."))}</div>
    <div class="knowledge-map-grid">
      <div class="knowledge-map-visual">
        <svg class="knowledge-map-svg" viewBox="0 0 380 336" role="img" aria-label="${escapeHtml(uiT("knowledge_map_aria", "Knowledge map of practice skills by level and status"))}">
          ${orbits}
          ${edges.join("")}
          <circle class="knowledge-center" cx="${cx}" cy="${cy}" r="27"/>
          <text class="knowledge-center-text" x="${cx}" y="${cy - 2}">${escapeHtml(activeLabel)}</text>
          <text class="knowledge-center-sub" x="${cx}" y="${cy + 9}">${masteredCount}/${skills.length} ${escapeHtml(uiT("skills", "skills"))}</text>
          ${nodes}
        </svg>
        <div class="knowledge-legend" aria-label="${escapeHtml(uiT("knowledge_legend", "Knowledge map legend"))}">
          <span><i class="knowledge-swatch" style="background:#3f7f60;"></i>${escapeHtml(uiT("status_verified", "Verified"))} (${statusCounts.mastered})</span>
          <span><i class="knowledge-swatch" style="background:#b7793c;"></i>${escapeHtml(uiT("status_advanced", "Advanced"))} (${statusCounts.advanced})</span>
          <span><i class="knowledge-swatch" style="background:#2f6b4f;"></i>${escapeHtml(knowledgeStatusLabel("in_progress"))} (${statusCounts.in_progress})</span>
          <span><i class="knowledge-swatch" style="background:#d8cdb8;"></i>${escapeHtml(knowledgeStatusLabel("available"))} (${statusCounts.available})</span>
          <span><i class="knowledge-swatch" style="background:#a09b88;"></i>${escapeHtml(knowledgeStatusLabel("locked"))} (${statusCounts.locked})</span>
          <span><i class="knowledge-swatch" style="background:transparent;border:2px solid #b7793c;"></i>${escapeHtml(uiT("next_up", "Next up"))}</span>
          ${weakCount ? `<span><i class="knowledge-swatch" style="background:transparent;border:2px dashed #a54138;"></i>${escapeHtml(uiT("needs_review", "Needs review"))} (${weakCount})</span>` : ""}
        </div>
      </div>
      <div class="knowledge-map-info">
        <div id="knowledge-map-detail" class="knowledge-detail">${knowledgeDetailHtml(selectedId)}</div>
        ${nextButton}
        <div class="knowledge-bands">${bandSummaries}</div>
      </div>
    </div>`;
  const detail = card.querySelector("#knowledge-map-detail");
  $("map-return").onclick = focusHomeAction;
  const selectSkill = (id) => {
    knowledgeSelectedSkillId = id;
    card.querySelectorAll(".knowledge-node").forEach((n) =>
      n.classList.toggle("k-selected", n.dataset.skillId === id));
    if (detail) detail.innerHTML = knowledgeDetailHtml(id);
  };
  const nextBtn = card.querySelector("[data-map-next]");
  if (nextBtn) nextBtn.onclick = () => {
    selectSkill(nextBtn.dataset.mapNext);
    const target = [...card.querySelectorAll(".knowledge-node")].find((n) => n.dataset.skillId === nextBtn.dataset.mapNext);
    target?.focus({ preventScroll: true });
  };
  card.querySelectorAll(".knowledge-node").forEach((node) => {
    const select = () => selectSkill(node.dataset.skillId);
    node.addEventListener("click", select);
    node.addEventListener("keydown", (ev) => {
      if (ev.key === "Enter" || ev.key === " ") {
        ev.preventDefault();
        select();
      }
    });
  });
}

async function loadCurriculumMap() {
  const res = await apiFetch("/api/curriculum/map");
  if (!res.ok) return;
  const data = await res.json();
  const box = $("curriculum-map-list");
  box.innerHTML = "";
  const graph = data.objective_graph;
  curriculumProvenance = new Map((graph?.provenance_records || []).map((r) => [r.id, r]));
  renderKnowledgeMap(graph);
  if (graph && (graph.objectives?.length || graph.band_counts?.length || graph.total_count)) {
    const rec = graph.recommended || graph.objectives?.find((o) => o.id === graph.recommended_objective_id);
    const w = (key) => `${Math.round((graph.weights?.[key] || 0) * 100)}%`;
    const summary = document.createElement("div");
    summary.className = "card";
    summary.innerHTML = `<div class="meta-row">
        <strong>Source-backed curriculum graph</strong>
        <span class="badge">${escapeHtml(String(graph.active_qc_level || "").toUpperCase())} active band</span>
      </div>
      <div class="lesson-note" style="margin-top:0.35rem;">
        ${graph.mastered_count || 0} mastered · ${graph.in_progress_count || 0} in progress · ${graph.available_count || 0} available · ${graph.locked_count || 0} locked / ${graph.total_count || 0} objectives.
        Priority: frequency ${w("frequency")}, level ${w("level_proximity")}, utility ${w("communicative_utility")}, gap ${w("knowledge_gap")}, prerequisites ${w("prerequisite_centrality")}, interests ${w("personal_relevance")}.
      </div>
      ${rec ? `<div style="margin-top:0.6rem;">
        <strong>Suggested objective:</strong> ${escapeHtml(rec.title)}
        <span class="badge">${escapeHtml(objectiveKindLabel(rec.kind))}</span>
        <span class="badge">${escapeHtml(objectiveStatusLabel(rec.status))} · ${Math.round((rec.mastery_probability || 0) * 100)}% mastery</span>
        <div class="lesson-note" style="margin-top:0.15rem;">${escapeHtml(rec.description_en || rec.source_ref || "")}</div>
      </div>` : ""}
    `;
    box.appendChild(summary);
    const bandOrder = { A1: 1, A2: 2, B1: 3, B2: 4, C1: 5, C2: 6 };
    const activeBand = qcBandLabel(graph.active_qc_level);
    const byBand = new Map();
    (graph.objectives || []).forEach((o) => {
      const band = o.cefr_band || "Other";
      if (!byBand.has(band)) byBand.set(band, []);
      byBand.get(band).push(o);
    });
    let bandSummaries;
    if (Array.isArray(graph.band_counts) && graph.band_counts.length) {
      bandSummaries = graph.band_counts.slice();
      byBand.forEach((items, band) => {
        if (!bandSummaries.some((b) => b.band === band)) {
          bandSummaries.push({ band, total_count: items.length,
            mastered_count: items.filter((o) => o.status === "mastered").length,
            in_progress_count: items.filter((o) => o.status === "in_progress").length,
            available_count: items.filter((o) => o.status === "available").length,
            locked_count: items.filter((o) => o.status === "locked").length });
        }
      });
    } else {
      bandSummaries = [...byBand.entries()].map(([band, items]) => ({
        band, total_count: items.length,
        mastered_count: items.filter((o) => o.status === "mastered").length,
        in_progress_count: items.filter((o) => o.status === "in_progress").length,
        available_count: items.filter((o) => o.status === "available").length,
        locked_count: items.filter((o) => o.status === "locked").length,
      }));
    }
    const bandCache = new Map();
    bandSummaries
      .sort((a, b) => (bandOrder[a.band] || 9) - (bandOrder[b.band] || 9))
      .forEach((summaryBand) => {
        const band = summaryBand.band || "Other";
        const items = byBand.get(band) || [];
        const details = document.createElement("details");
        details.className = "card";
        const bandActive = band === activeBand || items.some((o) => o.qc_level === graph.active_qc_level);
        details.open = bandActive;
        details.innerHTML = `<summary style="cursor:pointer;"><strong>${escapeHtml(band)}</strong> <span class="badge">${summaryBand.total_count || items.length} objectives</span> <span class="lesson-note">${summaryBand.mastered_count || 0} mastered · ${summaryBand.in_progress_count || 0} in progress · ${summaryBand.available_count || 0} available · ${summaryBand.locked_count || 0} locked</span></summary>`;
        const body = document.createElement("div");
        body.style.marginTop = "0.4rem";
        details.appendChild(body);
        if (items.length) {
          renderPagedObjectives(body, items);
        } else if (Array.isArray(graph.band_counts) && graph.band_counts.length) {
          body.innerHTML = `<div class="lesson-note" style="padding:0.35rem 0;">Open to load ${escapeHtml(band)} objectives…</div>`;
          details.addEventListener("toggle", async () => {
            if (!details.open || details.dataset.loaded === "1") return;
            details.dataset.loaded = "1";
            body.textContent = "Loading…";
            try {
              let loaded = bandCache.get(band);
              if (!loaded) {
                const r = await apiFetch(`/api/curriculum/map?band=${encodeURIComponent(band)}`);
                if (!r.ok) throw new Error();
                const d = await r.json();
                loaded = (d.objective_graph?.objectives || []).filter((o) => (o.cefr_band || "Other") === band);
                bandCache.set(band, loaded);
              }
              if (loaded.length) {
                renderPagedObjectives(body, loaded);
              } else {
                body.innerHTML = `<div class="lesson-note" style="padding:0.35rem 0;">No objectives in this band.</div>`;
              }
            } catch {
              details.dataset.loaded = "0";
              body.textContent = "Couldn’t load band objectives. Close and reopen to retry.";
            }
          });
        } else {
          body.innerHTML = `<div class="lesson-note" style="padding:0.35rem 0;">No objectives in this band.</div>`;
        }
        box.appendChild(details);
      });
  }
  (data.nodes || []).forEach((n) => {
    const csps = n.csps_level ? `<span class="badge">${escapeHtml(n.csps_level.toUpperCase())}</span>` : "";
    const div = document.createElement("div");
    div.className = "card";
    div.innerHTML = `<div class="meta-row"><strong>${escapeHtml(n.title)}</strong><span class="badge">${escapeHtml(n.cefr_band)} / ${escapeHtml(n.qc_level.toUpperCase())}</span>${csps}</div>
      <div style="font-size:0.84rem;color:var(--muted);">${escapeHtml(n.summary)}</div>`;
    box.appendChild(div);
  });
}

let gapsScope = "active";
let gapsCache = null;

function inferQueueQcLevel(q) {
  const id = String(q.id || "").toLowerCase();
  const src = String(q.source_name || "").toLowerCase();
  if (id.includes("sofad") || src.includes("cxn-2") || src.includes("sofad") || /^sa\d+\b/.test(src)) {
    return "qc2";
  }
  return "other";
}

function gapGroupKey(g) {
  const comp = String(g.missing_competency || "");
  const m = comp.match(/CXN-2\s*·\s*(SA\d+)/i);
  if (m) return `SOFAD Connexion 2 · ${m[1].toUpperCase()}`;
  return `${String(g.qc_level || "other").toUpperCase()} · General`;
}

function queueBucketKey(q) {
  const id = String(q.id || "");
  if (id.startsWith("pr_sofad_stt_") || id.startsWith("pr_stt_")) {
    return "Audio/video Whisper drafts awaiting human transcript";
  }
  if (id.startsWith("pr_sofad_sofad_")) {
    return "Audio tracks with partial span alignment";
  }
  if (id.startsWith("pr_sofad_wb_")) {
    return "Workbook pages without a printed answer key";
  }
  return "Other parse review items";
}

function naturalSortKeys(keys) {
  return keys.sort((a, b) => a.localeCompare(b, undefined, { numeric: true, sensitivity: "base" }));
}

function renderGapsQueue() {
  const box = $("gaps-list");
  if (!gapsCache) return;
  const activeQc = ($("band-select").value || "qc3").toLowerCase();
  const activeOpt = $("band-select").selectedOptions?.[0]?.textContent || activeQc.toUpperCase();
  const allGaps = gapsCache.content_gaps || [];
  const allQueue = gapsCache.parse_review_queue || [];

  const gaps = gapsScope === "active"
    ? allGaps.filter((g) => String(g.qc_level || "").toLowerCase() === activeQc)
    : allGaps;
  const queue = gapsScope === "active"
    ? allQueue.filter((q) => {
        const lvl = inferQueueQcLevel(q);
        return lvl === activeQc || lvl === "other";
      })
    : allQueue;

  $("btn-gaps-scope-active").classList.toggle("primary", gapsScope === "active");
  $("btn-gaps-scope-all").classList.toggle("primary", gapsScope === "all");
  $("btn-gaps-scope-active").textContent = `Active band (${activeOpt})`;
  $("btn-gaps-scope-all").textContent = `All bands (${allGaps.length} gaps · ${allQueue.length} queue)`;

  let html = `<p style="margin:0 0 0.5rem;"><strong>Open Content Gaps (${gaps.length}):</strong></p>`;
  if (gaps.length === 0) {
    const otherCount = allGaps.length - gaps.length;
    html += `<div style="font-size:0.86rem;padding:0.6rem 0.75rem;border:1px solid var(--border);border-radius:8px;background:var(--panel-2);">
      <span style="color:var(--ok);font-weight:600;">No open content gaps in ${escapeHtml(activeOpt)}.</span>
      ${otherCount > 0 ? `<span style="color:var(--muted);"> (${otherCount} unkeyed optional item${otherCount === 1 ? "" : "s"} tracked in other bands — <button type="button" class="btn" data-show-all-gaps="1" style="padding:0.15rem 0.45rem;font-size:0.78rem;margin-left:0.25rem;">Show all bands</button>)</span>` : ""}
    </div>`;
  } else {
    const grouped = new Map();
    gaps.forEach((g) => {
      const k = gapGroupKey(g);
      if (!grouped.has(k)) grouped.set(k, []);
      grouped.get(k).push(g);
    });
    const keys = naturalSortKeys([...grouped.keys()]);
    const openByDefault = gaps.length <= 6;
    html += keys.map((k) => {
      const items = grouped.get(k);
      const mods = [...new Set(items.map((x) => String(x.skill_modality || "")))].join(" · ");
      const idsJson = escapeHtml(JSON.stringify(items.map((x) => x.id)));
      const rows = items.map((g) => `
        <div style="display:flex;justify-content:space-between;align-items:flex-start;gap:0.6rem;padding:0.4rem 0;border-top:1px solid var(--border);font-size:0.83rem;">
          <div>
            <div><span class="badge" style="margin-right:0.3rem;">${escapeHtml(g.qc_level.toUpperCase())} · ${escapeHtml(g.skill_modality)}</span><strong>${escapeHtml(g.missing_competency)}</strong></div>
            <div style="color:var(--muted);font-size:0.78rem;margin-top:0.15rem;">${escapeHtml(g.reason || "")}${g.reason && g.suggested_human_source ? " · " : ""}${escapeHtml(g.suggested_human_source || "")}</div>
          </div>
          <button type="button" class="btn" data-resolve-gap="${escapeHtml(g.id)}" style="padding:0.2rem 0.5rem;font-size:0.75rem;flex-shrink:0;">Mark resolved</button>
        </div>`).join("");
      return `<details${openByDefault ? " open" : ""} style="border:1px solid var(--border);border-radius:8px;padding:0.5rem 0.7rem;margin-bottom:0.45rem;background:var(--panel);">
        <summary style="cursor:pointer;display:flex;justify-content:space-between;align-items:center;gap:0.5rem;font-size:0.86rem;">
          <span><strong>${escapeHtml(k)}</strong> <span class="badge">${items.length}</span> <span style="color:var(--muted);font-size:0.78rem;">${escapeHtml(mods)}</span></span>
          <button type="button" class="btn" data-resolve-gap-group="${idsJson}" style="padding:0.18rem 0.5rem;font-size:0.74rem;">Resolve group</button>
        </summary>
        <div style="margin-top:0.45rem;">${rows}</div>
      </details>`;
    }).join("");
  }

  html += `<p style="margin:0.9rem 0 0.5rem;"><strong>Parse Review Queue (${queue.length}):</strong></p>`;
  if (queue.length === 0) {
    const otherQ = allQueue.length - queue.length;
    html += `<div style="font-size:0.84rem;color:var(--muted);">No parse review items in ${escapeHtml(activeOpt)}.${otherQ > 0 ? ` (${otherQ} in other bands.)` : ""}</div>`;
  } else {
    const buckets = new Map();
    queue.forEach((q) => {
      const k = queueBucketKey(q);
      if (!buckets.has(k)) buckets.set(k, []);
      buckets.get(k).push(q);
    });
    html += [...buckets.entries()].map(([k, items]) => {
      const idsJson = escapeHtml(JSON.stringify(items.map((x) => x.id)));
      const rows = items.map((q) => {
        const raw = q.raw_extracted_text
          ? `<details style="margin-top:0.2rem;"><summary style="cursor:pointer;color:var(--accent);font-size:0.78rem;">View raw extracted text</summary><pre style="white-space:pre-wrap;font-size:0.76rem;background:var(--panel-2);padding:0.45rem;border-radius:6px;margin:0.25rem 0 0;">${escapeHtml(q.raw_extracted_text)}</pre></details>`
          : "";
        return `<div style="display:flex;justify-content:space-between;align-items:flex-start;gap:0.6rem;padding:0.4rem 0;border-top:1px solid var(--border);font-size:0.82rem;">
          <div style="min-width:0;flex:1;"><strong>${escapeHtml(q.source_name)}:</strong> ${escapeHtml(q.reason)}${raw}</div>
          <button type="button" class="btn" data-resolve-prq="${escapeHtml(q.id)}" style="padding:0.18rem 0.45rem;font-size:0.74rem;flex-shrink:0;">Resolve</button>
        </div>`;
      }).join("");
      return `<details style="border:1px solid var(--border);border-radius:8px;padding:0.5rem 0.7rem;margin-bottom:0.45rem;background:var(--panel);">
        <summary style="cursor:pointer;display:flex;justify-content:space-between;align-items:center;gap:0.5rem;font-size:0.85rem;">
          <span><strong>${escapeHtml(k)}</strong> <span class="badge">${items.length}</span></span>
          <button type="button" class="btn" data-resolve-prq-group="${idsJson}" style="padding:0.18rem 0.5rem;font-size:0.74rem;">Resolve group</button>
        </summary>
        <div style="margin-top:0.45rem;">${rows}</div>
      </details>`;
    }).join("");
  }

  box.innerHTML = html;
}

$("btn-gaps-scope-active").addEventListener("click", () => {
  gapsScope = "active";
  renderGapsQueue();
});
$("btn-gaps-scope-all").addEventListener("click", () => {
  gapsScope = "all";
  renderGapsQueue();
});

$("gaps-list").addEventListener("click", async (ev) => {
  const showAll = ev.target.closest("[data-show-all-gaps]");
  if (showAll) {
    gapsScope = "all";
    renderGapsQueue();
    return;
  }
  const singleGap = ev.target.closest("[data-resolve-gap]");
  const groupGap = ev.target.closest("[data-resolve-gap-group]");
  const singlePrq = ev.target.closest("[data-resolve-prq]");
  const groupPrq = ev.target.closest("[data-resolve-prq-group]");
  if (!singleGap && !groupGap && !singlePrq && !groupPrq) return;
  ev.preventDefault();
  ev.stopPropagation();
  const payload = { gap_ids: [], parse_review_ids: [] };
  if (singleGap) payload.gap_ids.push(singleGap.dataset.resolveGap);
  if (groupGap) payload.gap_ids.push(...JSON.parse(groupGap.dataset.resolveGapGroup || "[]"));
  if (singlePrq) payload.parse_review_ids.push(singlePrq.dataset.resolvePrq);
  if (groupPrq) payload.parse_review_ids.push(...JSON.parse(groupPrq.dataset.resolvePrqGroup || "[]"));
  const res = await apiFetch("/api/gaps-review/resolve", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(payload),
  });
  if (res.ok) await loadGapsQueue();
});

async function loadGapsQueue() {
  const res = await apiFetch("/api/gaps-review");
  if (!res.ok) return;
  gapsCache = await res.json();
  renderGapsQueue();
}


// --- Effortless Active Practice Engine Controller ---
const pState = {
  home: null,
  runner: null,
  usedHint: false,
  awaitingAdvance: false,
  awaitingSelfCheck: false,
  lastCheckedInput: "",
  inFlight: false,
  stayedOnHome: true,
  assistance: {
    exposed_choices: false,
    used_choice_selection: false,
    used_hint_or_example: false,
    used_chat_target_reveal: false,
    revealed_solution: false,
    audio_replays: 0,
  },
  choicesVisible: false,
  diffRevealed: false,
  lastGrade: null,
  lastUpdate: null,
  explanation: null,
  chatOpen: false,
  chatHistory: [],
  chatEpoch: 0,
  savedCaret: null,
  reqCounter: 0,
  sequenceBandFilter: null,
  autoPlayCorrect: localStorage.getItem("languages_autoplay_correct") !== "0",
  spellingRepeatPending: null,
  rewrite: null,
  lastRewrite: null,
};

const PRACTICE_LAB_KEY = "practice:lab:v1";
const PRACTICE_LAB_META = [
  { key: "self_check_diff", en: "Show answer differences in self-check",
    fr: "Afficher les différences en auto-vérification" },
  { key: "auto_parts", en: "Auto-start part-by-part sentence rehearsal",
    fr: "Démarrer la révision par parties automatiquement" },
  { key: "peek_guard", en: "Hide prompt while typing", fr: "Masquer la consigne pendant la saisie" },
  { key: "spelling_loop", en: "Spell a tricky word once more",
    fr: "Réépeler une fois un mot difficile" },
  { key: "rule_scaffold", en: "Show the rule with the correction", fr: "Afficher la règle avec la correction" },
  { key: "speak_gate", en: "Say correction aloud before retrying",
    fr: "Dire la correction à voix haute avant de réessayer" },
];
function loadPracticeLab() {
  const flags = Object.fromEntries(PRACTICE_LAB_META.map((item) => [item.key, false]));
  try {
    const saved = JSON.parse(localStorage.getItem(PRACTICE_LAB_KEY) || "{}");
    PRACTICE_LAB_META.forEach(({ key }) => { flags[key] = saved?.[key] === true; });
  } catch (_) {}
  return flags;
}
const practiceLab = loadPracticeLab();
function savePracticeLab() {
  try { localStorage.setItem(PRACTICE_LAB_KEY, JSON.stringify(practiceLab)); } catch (_) {}
}
function renderPracticeLabOptions() {
  const box = $("lab-options");
  if (!box) return;
  document.querySelector("#runner-lab > summary").textContent = uiLang === "fr"
    ? "Labo de pratique · essais" : "Practice lab · trial features";
  $("lab-description").textContent = uiLang === "fr"
    ? "Options propres à cet appareil. Les choix et leur utilisation sont comptabilisés. Aucun enregistrement vocal."
    : "Settings stay on this device. Attempts record which options were on and used. No voice recording.";
  box.replaceChildren();
  PRACTICE_LAB_META.forEach((item) => {
    const label = document.createElement("label");
    label.className = "lesson-note";
    const cb = document.createElement("input");
    cb.type = "checkbox";
    cb.id = `lab-${item.key.replaceAll("_", "-")}`;
    cb.dataset.lab = item.key;
    cb.checked = Boolean(practiceLab[item.key]);
    cb.addEventListener("change", () => {
      practiceLab[item.key] = cb.checked;
      savePracticeLab();
      if (item.key === "peek_guard") syncPeekGuard(activeInputEl()?.value || "");
      if (item.key === "spelling_loop" && !cb.checked) {
        clearRepeatState();
        pState.spellingRetry = null;
        if (pState.spellingRepeatPending) $("spelling-repeat-skip")?.click();
      }
    });
    label.append(cb, document.createTextNode(uiLang === "fr" ? item.fr : item.en));
    box.append(label);
  });
}

document.querySelectorAll(".seq-band-pill").forEach((btn) => {
  btn.addEventListener("click", () => {
    pState.sequenceBandFilter = btn.dataset.band || "ALL";
    document.querySelectorAll(".seq-band-pill").forEach((b) => {
      b.classList.toggle("primary", b.dataset.band === pState.sequenceBandFilter);
    });
    renderCourseLibrary();
  });
});

const autoPlayEl = $("toggle-autoplay-correct");
if (autoPlayEl) {
  autoPlayEl.checked = pState.autoPlayCorrect;
  autoPlayEl.addEventListener("change", () => {
    pState.autoPlayCorrect = autoPlayEl.checked;
    localStorage.setItem("languages_autoplay_correct", pState.autoPlayCorrect ? "1" : "0");
    focusPracticeInput();
  });
}

function anyAssisted(a) {
  if (!a) return false;
  return Boolean(a.exposed_choices || a.used_choice_selection || a.used_hint_or_example || a.used_chat_target_reveal || a.revealed_solution);
}

function updateAssistBadge() {
  const b = $("ex-assist-badge");
  if (!b) return;
  b.style.display = anyAssisted(pState.assistance) ? "inline-flex" : "none";
}

function observeHelp(kind) {
  const c = attemptClock;
  if (!c || c.checked || c.waiting) return;
  tickAttempt();
  c.assistance ??= c.active;
  c.helpKind ??= kind;
  if (kind !== "choices" && kind !== "solution") c.hint ??= c.active;
}

function recordAudioExposureOnly(runner, presentation) {
  if (!runner?.set || runner !== pState.runner || runner.presentation_id !== presentation) return;
  recordObservation({
    kind: "audio_exposure", version: 1, status: "started", revision: 1,
    id: newObservationId(), presentation_id: presentation,
    slot_index: runner.set.current_idx,
  });
}

async function persistAssist(partialFlags, draft, helpKind = "hint") {
  if (!pState.runner?.set || pState.rewrite || pState.partBuild) return;
  const runner = pState.runner;
  const slot = runner.set.slots[runner.set.current_idx];
  const completed = Boolean(slot?.completed);
  // Hidden intro inputs and read-only corrections aren't learner drafts.
  if ($("runner-exercise-stage").style.display === "none" ||
      (slot?.retry_arm && activeInputEl()?.readOnly)) draft = undefined;
  if (!completed) {
    if (anyAssisted(partialFlags)) observeHelp(partialFlags.exposed_choices ? "choices" :
      partialFlags.revealed_solution ? "solution" : helpKind);
    Object.assign(pState.assistance, partialFlags || {});
    if (partialFlags?.used_hint_or_example) pState.usedHint = true;
    updateAssistBadge();
  }
  const exposureKind = helpKind === "solution" ? "reveal" :
    ["lesson", "transcript", "glossary"].includes(helpKind) ? "source" : "help";
  try {
    const res = await apiFetch("/api/practice/assist", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        set_id: runner.set.set_id, slot_index: runner.set.current_idx,
        presentation_id: runner.presentation_id,
        assistance: completed ? (partialFlags || {}) : pState.assistance,
        current_draft: completed ? null : (draft !== undefined ? draft : null),
        exposure_kind: exposureKind,
      }),
    });
    if (res.ok) {
      const data = await res.json();
      if (!completed && runner === pState.runner && data.set && !data.stale_ignored) {
        pState.runner.set = data.set;
        const s = data.set.slots?.[data.set.current_idx];
        if (s?.assistance) {
          pState.assistance = { ...pState.assistance, ...s.assistance };
          updateAssistBadge();
        }
      }
    }
  } catch (_) {}
}

function switchView(viewId) {
  if (viewId !== "view-practice") pauseAttempt();
  if (viewId !== "view-listen" && ["listening", "reading", "speaking"].includes(decision?.choice)) endDecision(false);
  $("view-listen").classList.toggle("guided", viewId === "view-listen" &&
    decision?.status === "selected" && ["listening", "reading", "speaking"].includes(decision.choice));
  document.body.dataset.activeView = viewId;
  if (viewId !== "view-practice") {
    resetPracticeAudio();
    closeRunnerContext();
  }
  if (viewId !== "view-listen") {
    leaveListenPane();
    const immAudio = $("imm-audio");
    if (immAudio && !immAudio.paused) immAudio.pause();
    const pdAudio = $("pdrill-audio");
    if (pdAudio && !pdAudio.paused) pdAudio.pause();
  }
  closeGlossaryPopover();
  document.querySelectorAll(".view-section").forEach((s) => s.classList.toggle("active", s.id === viewId));
  if (viewId === "view-practice") resumeAttempt();
  if (viewId === "view-sequence") {
    renderSequenceView();
    if ($("course-library").open) renderCourseLibrary();
  }
  if (viewId === "view-listen") return ensureListenLoaded();
  if (viewId === "view-tools") {
    if ($("more-progress")?.open) loadTutorDiff();
    if ($("more-curriculum")?.open) loadCurriculumMap();
    if ($("more-gaps")?.open) loadGapsQueue();
  }
}
document.querySelectorAll("[data-view]").forEach((btn) => {
  btn.addEventListener("click", () => switchView(btn.dataset.view));
});
function focusHomeAction() {
  $("ph-plan").open = false;
  $("btn-practice-continue").focus({preventScroll:true});
  window.scrollTo({top:0, behavior:"instant"});
}

async function goHome() {
  const reviewedClip = pDrillState.path && pDrillState.checked;
  if (pState.runner?.set && $("practice-runner-card").style.display !== "none") {
    const inp = activeInputEl();
    if (inp) await persistAssist({}, inp.value);
  }
  switchView("view-practice");
  pState.stayedOnHome = true;
  showHomeCard();
  if (reviewedClip) {
    $("btn-practice-continue").disabled = true;
    await loadPracticeHome();
  }
  renderPracticeHome();
  renderKnowledgeMap();
  focusHomeAction();
}
document.querySelectorAll("[data-home-link]").forEach((btn) => {
  btn.addEventListener("click", goHome);
});
$("btn-home-title").addEventListener("click", goHome);

function originLabel(origin) {
  if (origin === "official") return "Official";
  if (origin === "adaptation") return "Adaptation";
  return "Practice variation";
}

function stageLabel(stage, slot) {
  if (uiLang === "fr") {
    if (slot?.chat_review) return "De vos questions · rappel";
    if (slot?.feature_tag === "dictation") return slot.is_review ? "Révision · Dictée" : "Dictée";
    if (slot?.is_review) return `Révision · ${slot.skill_id.split("_").slice(0, 2).join(" ").toUpperCase()}`;
    if (slot?.is_requeued_error) return "Nouvel essai · de mémoire";
    if (stage === "supported") return "Avec soutien";
    if (stage === "guided_typing") return "De mémoire";
    if (stage === "fresh_production") return "Production autonome";
    return "Tâche communicative";
  }
  if (slot?.chat_review) return "From your questions · recall";
  if (slot?.feature_tag === "dictation") return slot.is_review ? "Review · Dictation" : "Dictation";
  if (slot?.is_review) return `Review · ${slot.skill_id.split("_").slice(0, 2).join(" ").toUpperCase()}`;
  if (slot?.is_requeued_error) return "Retry · from memory";
  if (stage === "supported") return "Supported";
  if (stage === "guided_typing") return "From memory";
  if (stage === "fresh_production") return "Fresh production";
  return "Communicative task";
}

function activeInputEl() {
  const ex = pState.runner?.exercise;
  return ex && ex.kind === "timetable_task" ? $("ex-textarea-input") : $("ex-text-input");
}

function practiceTypingTarget() {
  return pState.spellingRepeatPending ? $("spelling-repeat-input") : activeInputEl();
}

function focusPracticeInput() {
  const el = practiceTypingTarget();
  if (el && el.style.display !== "none") {
    setTimeout(() => {
      if (el === practiceTypingTarget() && !$("part-cue")?.getClientRects().length &&
          !document.querySelector("dialog[open]")) el.focus();
    }, 20);
  }
}

function showHomeCard() {
  finishAttempt();
  if (decisionSet) endDecision(false);
  closeRunnerContext();
  if ($("practice-home-card").style.display === "none") $("ph-plan").open = false;
  $("practice-home-card").style.display = "block";
  $("practice-runner-card").style.display = "none";
  $("practice-summary-card").style.display = "none";
  if ($("home-dashboard")) $("home-dashboard").style.display = "block";
}

function showRunnerCard() {
  $("practice-home-card").style.display = "none";
  $("practice-runner-card").style.display = "block";
  $("practice-summary-card").style.display = "none";
  if ($("home-dashboard")) $("home-dashboard").style.display = "none";
}

function showSummaryCard() {
  closeRunnerContext();
  $("practice-home-card").style.display = "none";
  $("practice-runner-card").style.display = "none";
  $("practice-summary-card").style.display = "block";
  if ($("home-dashboard")) $("home-dashboard").style.display = "none";
}

function isSofadSkill(sk) {
  return Boolean(sk && (String(sk.id || "").startsWith("sofad_") || String(sk.source?.par_ici_ref || "").includes("Connexion 2")));
}

function isSofadEpisode(ep) {
  return ep?.cefr_band === "A1" && /Connexion 2|SOFAD CXN-2/.test(ep.par_ici_ref);
}

function formatEpisodeEyebrow(sk, ep) {
  if (isSofadSkill(sk)) {
    return `SOFAD Connexion 2 (${sk.cefr_band} / ${sk.qc_level.toUpperCase()}) · SA ${sk.episode}${ep ? " — " + ep.title : ""}`;
  }
  return `Par ici ${sk.cefr_band} / ${sk.qc_level.toUpperCase()} · Épisode ${sk.episode}${ep ? " — " + ep.title : ""}`;
}

function objectiveKindLabel(kind) {
  return ({ competency: "Competency", situation: "Situation", lexeme: "Building block", expression: "Expression", grammar: "Grammar", discourse: "Discourse", pronunciation: "Pronunciation", orthography: "Orthography", communicative_function: "Communicative function", theme: "Theme", sociocultural: "Sociocultural" })[kind] || kind || "Objective";
}

function objectiveStatusLabel(status) {
  return ({ locked: "Locked", available: "Available", in_progress: "In progress", mastered: "Mastered" })[status] || status || "Available";
}

function formatObjectiveHtml(skillId) {
  const g = pState.home?.curriculum_graph;
  const obj = g?.skill_objectives?.[skillId];
  if (!obj) return "";
  const mastery = Math.round((obj.mastery_probability || 0) * 100);
  const blocked = obj.blocked_by_count ?? (obj.blocked_by || []).length;
  const lexemes = g.skill_lexemes?.[skillId] || [];
  const lexNames = lexemes.slice(0, 5).map((l) => typeof l === "string" ? l : l?.title).filter(Boolean);
  const lexNote = lexNames.length
    ? `<div><strong>Lexical building blocks (FLELex):</strong> ${lexNames.map(escapeHtml).join(" · ")}${lexemes.length > 5 ? ` · +${lexemes.length - 5} more` : ""}</div>`
    : "";
  return `<div class="objective-note" data-objective-id="${escapeHtml(obj.id)}">
    <div><strong>Objective (${escapeHtml(objectiveKindLabel(obj.kind))}):</strong> ${escapeHtml(objectiveStatusLabel(obj.status))} · ${mastery}% mastery · priority ${Number(obj.priority_score || 0).toFixed(2)}${blocked ? ` · ${blocked} prerequisite${blocked === 1 ? "" : "s"} pending` : ""}</div>
    ${lexNote}
  </div>`;
}

function formatSourceHtml(sk, ex) {
  if (!sk) return "";
  const s = sk.source || {};
  const sofad = isSofadSkill(sk);
  const primaryLabel = sofad ? "Course" : "Par ici";
  const secondaryLabel = sofad ? "Audio / Companion" : "Francium";
  const fr = s.francium_ref ? `<div><strong>${secondaryLabel}:</strong> ${escapeHtml(s.francium_ref)}</div>` : "";
  const exNote = ex ? `<div><strong>This item (${originLabel(ex.origin)}):</strong> ${escapeHtml(ex.source_note)}</div>` : "";
  const vids = (sk.authentic_media_urls || []).map((v) =>
    `<div><strong>Authentic media:</strong> <a href="${escapeHtml(v.url)}" target="_blank" rel="noopener">${escapeHtml(v.title)}</a> (${escapeHtml(v.source_note)})</div>`
  ).join("");
  return `<div><strong>${primaryLabel}:</strong> ${escapeHtml(s.par_ici_ref || "")} — ${(s.par_ici_objectives || []).map(escapeHtml).join(" · ")}</div>
    ${fr}
    ${exNote}
    ${vids}
    <div><strong>Attribution:</strong> ${escapeHtml(s.attribution || "")}</div>
    ${formatObjectiveHtml(sk.id)}`;
}

let practiceAudioRate = 1.0;
let practiceAudioAttempt = 0;
let activePlay = null; // {play, seeked}
const practiceAudioEl = $("practice-audio");

function setAudioOriginTag(el, asset, showSpeaker = false) {
  const origin = asset.origin;
  let key;
  switch (origin) {
    case "human_quebec": key = "audio_human_qc"; break;
    case "human_french": key = "audio_human_fr"; break;
    case "neural_tts_fr_ca": key = "audio_tts_ca"; break;
    case "neural_tts_french": key = "audio_tts_fr"; break;
    default: key = "audio_origin_unknown";
  }
  el.className = "audio-tag";
  el.classList.toggle("human", origin === "human_quebec" || origin === "human_french");
  const label = document.createElement("span");
  label.dataset.i18n = key;
  label.textContent = uiT(key);
  el.replaceChildren(label);
  if (key === "audio_origin_unknown") return false;
  if (showSpeaker && asset.speaker) el.append(` · ${asset.speaker}`);
  return true;
}

function clearPlayingAudioButtons() {
  document.querySelectorAll(".audio-btn.playing, .vocab-chip.playing").forEach((b) => {
    b.classList.remove("playing");
    if (b.dataset.idleLabel) b.textContent = b.dataset.idleLabel;
  });
}

function stopPracticeAudio(status = "interrupted") {
  ++practiceAudioAttempt;
  practiceAudioEl.onended = practiceAudioEl.onerror = practiceAudioEl.onpause = null;
  practiceAudioEl.onseeking = null;
  if (activePlay) {
    const {play, seeked} = activePlay;
    activePlay = null;
    const ms = Math.round(practiceAudioEl.duration * 1000);
    const duration_ms = ms > 0 && ms <= 3600000 ? ms : 0;
    // HTMLMediaElement.played is a normalized union of actually played
    // ranges, excluding seeks, buffering and overlap. A seek still
    // breaks a natural completion even if coverage later reaches 90%.
    const ranges = practiceAudioEl.played;
    let seconds = 0;
    for (let i = 0; i < ranges.length; i++) seconds += ranges.end(i) - ranges.start(i);
    const coverage_ms = Math.min(duration_ms, Math.round(seconds * 1000));
    const finalStatus = status === "ended" && (seeked || !duration_ms) ? "interrupted" : status;
    recordObservation({...play, revision:2, duration_ms, coverage_ms, status: finalStatus});
  }
  practiceAudioEl.pause();
  clearPlayingAudioButtons();
  $("practice-audio-status").textContent = "";
}
window.addEventListener("pagehide", () => stopPracticeAudio());

function resetPracticeAudio() {
  stopPracticeAudio();
  practiceAudioEl.dataset.assetUrl = "";
  practiceAudioEl.removeAttribute("src");
  practiceAudioEl.load();
}

function playPracticeAudio(asset, btnEl, opts = {}) {
  if (!asset || !asset.url || !practiceAudioEl) return;
  const role = opts.role || "";
  const isSamePlaying =
    practiceAudioEl.dataset.assetUrl === asset.url && practiceAudioEl.dataset.role === role &&
    !practiceAudioEl.paused && !practiceAudioEl.ended;
  stopPracticeAudio();
  if (opts.toggleIfPlaying && isSamePlaying) return;
  const runner = pState.runner;
  const presentation = runner?.presentation_id;
  const ref = runner?.audio_refs?.[role];
  const runnerAsset = role ? runner?.exercise?.[role + "_audio"] : null;
  const slot = runner?.set?.slots?.[runner.set.current_idx];
  const play = role && ref && presentation && runnerAsset === asset
    ? {kind:"audio", version:3, id:newObservationId(), presentation_id:presentation,
       slot_index:runner.set.current_idx, asset_ref:ref, role, trigger:opts.auto ? "auto" : "manual"}
    : null;
  const fallbackExposure = Boolean(
    !play && role && presentation && runnerAsset === asset &&
    (slot?.first_attempt_done || slot?.completed)
  );
  const attempt = practiceAudioAttempt;
  if (btnEl) {
    btnEl.classList.add("playing");
    if (btnEl.classList.contains("audio-btn")) {
      if (!btnEl.dataset.idleLabel) btnEl.dataset.idleLabel = btnEl.textContent;
      btnEl.textContent = "Pause";
    }
  }
  practiceAudioEl.dataset.role = role;
  if (practiceAudioEl.dataset.assetUrl !== asset.url || practiceAudioEl.error) {
    practiceAudioEl.dataset.assetUrl = asset.url;
    // Bypass day-long cached copies of the original, overlong studio cuts.
    practiceAudioEl.src = /^\/api\/player\/audio\/sofad_cxn2_sa1_(a1_item_d0[46]|a3_item_[eg])$/.test(asset.url)
      ? asset.url + "?cut=2" : asset.url;
  }
  practiceAudioEl.load();
  practiceAudioEl.playbackRate = practiceAudioRate;
  const failed = (err) => {
    if (attempt !== practiceAudioAttempt) return;
    if (err && (err.name === "NotAllowedError" || err.name === "AbortError") && !practiceAudioEl.error) {
      stopPracticeAudio();
      if (err.name === "NotAllowedError") {
        $("practice-audio-status").textContent = "Auto-play blocked by browser — press Replay (Esc) or tap the audio button to listen.";
      }
      return;
    }
    stopPracticeAudio("failed");
    // Force a new load on retry, even if play() failed before a media error.
    practiceAudioEl.dataset.assetUrl = "";
    $("practice-audio-status").textContent = "Audio unavailable. Select the audio button again to retry.";
  };
  practiceAudioEl.onended = () => {
    if (attempt === practiceAudioAttempt && practiceAudioEl.ended) stopPracticeAudio("ended");
  };
  practiceAudioEl.onpause = () => {
    if (attempt === practiceAudioAttempt && practiceAudioEl.paused && !practiceAudioEl.ended &&
        !practiceAudioEl.error) stopPracticeAudio();
  };
  practiceAudioEl.onseeking = () => {
    if (attempt === practiceAudioAttempt && activePlay) activePlay.seeked = true;
  };
  practiceAudioEl.onerror = () => {
    if (practiceAudioEl.error) failed(practiceAudioEl.error);
  };
  const clock = attemptClock;
  practiceAudioEl.play().then(() => {
    if (attempt !== practiceAudioAttempt || runner !== pState.runner ||
        presentation !== pState.runner?.presentation_id) return;
    if (play) {
      activePlay = {play, seeked: false};
      recordObservation({...play, status:"started", revision:1, duration_ms:0, coverage_ms:0});
    } else if (fallbackExposure) {
      // Pack refresh may leave the current asset without a versioned
      // reference. Confirmed post-check playback still resets spacing.
      recordAudioExposureOnly(runner, presentation);
    }
    if (clock && clock === attemptClock && !clock.checked && role === "prompt") {
      tickAttempt();
      clock.played = true;
      if (!opts.auto) clock.replays = Math.min(100, clock.replays + 1);
    }
  }).catch(failed);
}

function replayCurrentPracticeAudio() {
  if (!pState.runner || !$("practice-runner-card").getClientRects().length) return false;
  if ($("runner-learn-card").style.display !== "none" && $("runner-exercise-stage").style.display === "none") {
    const exAudio = pState.runner.skill?.contrasting_examples?.[0]?.audio;
    if (exAudio) {
      playPracticeAudio(exAudio, null);
      return true;
    }
    return false;
  }
  const fbVisible = $("ex-feedback-box").style.display !== "none";
  const ex = pState.runner.exercise;
  if (fbVisible && ex?.answer_audio && (pState.awaitingAdvance || pState.awaitingSelfCheck || pState.diffRevealed)) {
    playPracticeAudio(ex.answer_audio, $("btn-answer-listen"), { role:"answer" });
    return true;
  }
  if (ex?.prompt_audio) {
    playPracticeAudio(ex.prompt_audio, $("btn-ex-listen"), { role:"prompt" });
    return true;
  }
  return false;
}

$("btn-audio-speed").addEventListener("click", () => {
  practiceAudioRate = practiceAudioRate === 1.0 ? 0.85 : 1.0;
  $("btn-audio-speed").textContent = practiceAudioRate === 1.0 ? "1.0x" : "0.85x";
  if (practiceAudioEl) practiceAudioEl.playbackRate = practiceAudioRate;
  focusPracticeInput();
});

let homeRequest = 0;
async function loadPracticeHome() {
  const request = ++homeRequest;
  try {
    const res = await apiFetch("/api/practice/home");
    if (!res.ok) return;
    const data = await res.json();
    if (request !== homeRequest) return;
    loginOverlay.classList.add("hidden");
    retryObservations();
    pState.home = data;
    syncProfileControls(data);
    renderPracticeHome();
    renderKnowledgeMap(data.curriculum_graph);
    if ($("view-sequence").classList.contains("active")) renderSequenceView();
    if ($("course-library").open) renderCourseLibrary();
  } catch (_) {}
}

function needsReps(sk) {
  return sk?.last_set_total > 1 && sk.last_independent_score < Math.ceil(sk.last_set_total * 0.8);
}

function practiceReason(sk) {
  if (!sk.last_set_total) return sk.one_sentence_rule;
  const score = `Last set: ${sk.last_independent_score}/${sk.last_set_total} unaided.`;
  return `${score} ${needsReps(sk) ? "Retry missed patterns. Aim for 80% without help." : sk.one_sentence_rule}`;
}

function ownerId(runner = pState.runner) {
  return runner?.set?.skill_id || runner?.skill?.id;
}

// This only changes the next suggestion in this tab; due dates stay server-owned.
function warmupDone(h) {
  return Boolean(h?.plan_date && sessionStorage.getItem("recall:warmup") === h.plan_date);
}

function finishWarmup() {
  if (pState.home?.plan_date) sessionStorage.setItem("recall:warmup", pState.home.plan_date);
}

let decision = null;
let decisionSet = null;
function decisionStage(status) {
  if (!decision || decision.status === status) return;
  decision.status = status;
  decision.revision++;
  recordObservation(decision);
}
function startedDecision(setId = null) {
  if (decisionSet && decisionSet !== setId) endDecision(false);
  if (decision?.status === "selected") {
    decisionSet = setId;
    decisionStage("started");
  }
}
function endDecision(completed) {
  if (decision?.status === "started") decisionStage(completed ? "completed" : "abandoned");
  decision = null;
  decisionSet = null;
}
function offerDecision(next, surface) {
  if (decision?.status === "started" || decision?.status === "selected") return;
  if (decision?.surface === surface && decision.action_id === next.actionId &&
      decision.skill_id === next.skill.id && decision.eligible === next.eligible) return;
  decision = {kind:"decision", id:newObservationId(), revision:0, surface,
    choice:next.choice, action_id:next.actionId, eligible:next.eligible, skill_id:next.skill.id};
  decisionStage("offered");
}
function runDecision(next, surface) {
  if (pState.inFlight) return;
  if (decision?.status !== "offered") endDecision(false);
  offerDecision(next, surface);
  decisionStage("selected");
  return next.run();
}

// Temporary adapter for Home responses predating the ranked list.
function legacyActions(h, queue) {
  const skill = h.skills.find(s => s.id === h.current_skill_id) || h.skills[0];
  const first = queue.find(item => item.kind !== "chat_focus");
  const actions = [];
  if (first || (!queue.length && (h.learning_path?.recall_counts?.total_due ?? h.due_reviews_count) > 0)) {
    actions.push({kind:"warmup", target_id:first?.id || "due"});
  }
  if (h.podcast_step?.drill) actions.push({kind:"listening", target_id:h.podcast_step.drill.clip_id});
  actions.push(h.all_skills_done
    ? {kind:"practice", target_id:"ep4_s3_timetable_appointment_task", mode:"more_reps", familiar:true}
    : {kind:"practice", target_id:skill.id, mode:needsReps(skill) ? "targeted" : "standard"});
  return actions;
}

function speakingMutedThisSession() {
  try { return sessionStorage.getItem("languages_mute_speaking_session") === "1"; } catch { return false; }
}
function muteSpeakingForSession() {
  try { sessionStorage.setItem("languages_mute_speaking_session", "1"); } catch {}
  if ($("verified-dialog")?.open) $("verified-dialog").close();
  renderPracticeHome();
}

function nextPractice({afterRecall = false, afterWord = false} = {}) {
  const h = pState.home, lp = h.learning_path;
  const set = h.active_runner?.set, slot = set?.slots[set.current_idx];
  const queue = groupedRecallQueue(lp);
  const step = h.podcast_step;
  const mutedSpeak = speakingMutedThisSession();
  const ranked = lp?.next_actions?.length ? lp.next_actions : legacyActions(h, queue);
  const speaking = lp?.stops?.find(s => s.kind === "speaking" && !s.completed);
  const source = lp?.stops?.find(s => s.kind === "skill" && s.skill_id === h.current_skill_id)?.sequence;
  const actions = set ? [
    ranked.find(a => a.kind === "resume" && a.target_id === set.set_id) ||
      {kind:"resume", target_id:set.set_id, skill_id:ownerId(h.active_runner)}
  ] : ranked.filter(a => {
    switch (a.kind) {
      case "warmup": return !afterRecall && !warmupDone(h) &&
        (a.target_id === "due" || queue.some(item => item.id === a.target_id));
      case "listening": return !h.all_skills_done && step?.skill_id === h.current_skill_id &&
        step?.drill?.clip_id === a.target_id && Number(localStorage.getItem("podcast:resumeAfter")) <= Date.now();
      case "speaking": return !mutedSpeak && speaking?.content_ref === a.target_id && speaking?.skill_id === a.skill_id;
      case "source": return source?.id && a.skill_id === h.current_skill_id;
      case "reading": case "practice": return true;
      default: return false;
    }
  });
  const vs = h.verified_stream;
  const strictOnly = Boolean(h.profile?.strict_publisher_only);
  if (!set && vs?.published) {
    if (strictOnly) {
      actions.length = 0;
      if (vs.holdout_due) actions.push({kind:"verified_holdout", target_id:"calibration"});
      if (vs.shadowing_due && !mutedSpeak) actions.push({kind:"verified_shadowing", target_id:"quebec_shadowing"});
      if (vs.practice_count > 0) actions.push({kind:"verified_practice", target_id:"strict_stream"});
    } else {
      if (vs.shadowing_due && !mutedSpeak) {
        actions.unshift({kind:"verified_shadowing", target_id:"quebec_shadowing"});
      }
      if (vs.due_blocks > 0 && vs.practice_count > 0) {
        actions.unshift({kind:"verified_practice", target_id:"due_blocks"});
      }
      if (vs.holdout_due) {
        actions.push({kind:"verified_holdout", target_id:"calibration"});
      }
    }
  }
  const word = !afterWord && !slot?.current_draft && !slot?.completed && !slot?.retry_arm && dueSpelling();
  // Never send a learner's spelling word or draft as an observation ID.
  if (word) actions.unshift({kind:"word", target_id:"local"});
  if (!actions.length) actions.push({kind:"practice", target_id:h.current_skill_id, mode:"standard"});
  const action = actions[0];
  const bits = {practice:1, resume:2, word:4, warmup:8, listening:16, reading:64, speaking:128, source:256};
  const eligible = actions.reduce((mask, a) => mask | bits[a.kind], 0);
  const target = action.target_skill_id || action.target_id;
  const skillId = action.kind === "practice" ? target : action.target_skill_id || action.skill_id;
  const skill = h.skills.find(s => s.id === skillId) || h.skills.find(s => s.id === h.current_skill_id) || h.skills[0];
  const episode = h.episodes?.find(e => e.episode === skill.episode && e.cefr_band === skill.cefr_band);
  const title = isSofadSkill(skill) && episode ? episode.title : skill.title;
  const meta = {actionId: action.action_id || `${action.kind}:${action.target_id}`};
  if (action.kind === "word") return {...meta, skill, eligible, choice:"word",
    title:"One word from memory", reason:"A quick spelling check before practice.", label:"Review word",
    run:() => reviewSpelling(word, () => runDecision(nextPractice({afterWord:true}), "handoff"))};
  if (action.kind === "resume") {
    return {...meta, skill, eligible, choice: "resume", title, reason: uiLang === "fr"
      ? `Reprenez à la question ${set.current_idx + 1} sur ${set.slots.length}.`
      : `Pick up at question ${set.current_idx + 1} of ${set.slots.length}.`,
      label: uiT("resume_practice", "Resume practice"),
      run: () => startPractice(ownerId(h.active_runner), set.mode, set.familiar_entry, null, true)};
  }
  if (action.kind === "warmup") {
    const target = queue.find(item => item.id === action.target_id ||
      item.exercise_id === action.target_id || item.phrase_id === action.target_id);
    const topic = target?.kind === "practice_review" && target.skill_title;
    return {...meta, skill, eligible, choice: "warmup",
      title: uiT("recall_warmup_title", "3-minute recall warm-up"),
      reason: topic ? (uiLang === "fr" ? `De mémoire : ${topic}` : `From memory: ${topic}`)
        : uiLang === "fr" ? "Retrouvez jusqu’à 5 réponses de mémoire avant de consulter les indices."
        : "Try up to 5 items from memory before using a hint.",
      label: uiT("start_recall_3min", "Start 3-min recall"),
      run: () => openRecallQueue(action.target_id, null, {
        opener: true, maxItems: action.max_items, budgetMs: action.budget_ms,
      })};
  }
  if (action.kind === "reading") return {...meta, skill, eligible, choice:"reading", title,
    reason:uiLang === "fr" ? "Lisez le passage et retenez deux expressions." : "Read the passage and remember two expressions.",
    label:uiT("read_lesson", "Read lesson"), run:() => openReadingById(action.target_id)};
  if (action.kind === "verified_shadowing") return {...meta, skill, eligible, choice:"speaking", isOral:true,
    title: uiLang === "fr" ? "Répétition orale québécoise" : "Québec oral shadowing",
    reason: uiLang === "fr" ? "Écoutez et répétez à voix haute un extrait québécois authentique." : "Listen and repeat aloud an authentic Québec recording.",
    label: uiLang === "fr" ? "Commencer l’ombre orale" : "Start shadowing",
    run: () => openVerifiedModal("shadowing")};
  if (action.kind === "verified_practice") return {...meta, skill, eligible, choice:"source",
    title: uiLang === "fr" ? "Pratique vérifiée (blocs dus)" : "Verified publisher practice",
    reason: uiLang === "fr" ? "Révision multi-contextes tirée de sources officielles vérifiées." : "Multi-context review from verified official Québec sources.",
    label: uiLang === "fr" ? "Continuer la pratique" : "Start verified review",
    run: () => openVerifiedModal("practice")};
  if (action.kind === "verified_holdout") return {...meta, skill, eligible, choice:"source",
    title: uiLang === "fr" ? "Vérification de transfert" : "Unseen transfer check",
    reason: uiLang === "fr" ? "Court bilan sur du matériel inédit pour mesurer vos vrais progrès." : "Short check on unseen publisher French to verify real transfer.",
    label: uiLang === "fr" ? "Commencer le bilan" : "Start transfer check",
    run: () => openVerifiedModal("holdout")};
  if (action.kind === "speaking") return {...meta, skill, eligible, choice:"speaking", isOral:true, title:speaking.title,
    reason:uiLang === "fr" ? "Résumez de mémoire, sans vos notes." : "Summarize from memory without your notes.",
    label:uiLang === "fr" ? "Parler pendant 60 s" : "Speak for 60 seconds", run:() => startContextualSpeaking(speaking)};
  if (action.kind === "source") return {...meta, skill, eligible, choice:"source", title:source.title,
    reason:uiLang === "fr" ? "Répondez avant de consulter le guide." : "Try the activity before checking the guide.",
    label:uiLang === "fr" ? "Commencer l’activité" : "Start activity", run:() => openSourceItem(source.id, action.target_id)};
  if (action.kind === "listening") {
    const due = (action.reason || step?.reason) === "due";
    return {...meta, skill, eligible, choice: "listening", podcast: true,
      title: due ? "Listen again from memory" : "Catch one word in conversation",
      reason: due ? "A Québec clip is due for review. Try it without a hint."
        : "Listen for one missing word in a Québec podcast.",
      label: "Listen now", run: () => startPathDrill(step)};
  }
  const run = () => startPractice(target, action.mode, action.familiar);
  if (h.all_skills_done) return {...meta, skill, eligible, choice: "practice",
    title: "Make an appointment", reason: "Work around a schedule conflict.",
    label: "Start practice", run};
  const focus = action.mode === "targeted";
  const recurring = focus && h.recurring?.skill_id === skill.id && h.recurring.missed_sets >= 2;
  const fr = uiLang === "fr";
  const reason = recurring
    ? `${fr ? "À retravailler" : "Focus on"} ${knowledgeWeakLabel(h.recurring.error_category)}.`
    : focus ? (fr ? "Reprenez les difficultés de la dernière série sans indice." : "Try the tricky parts of your last set without hints.")
    : isSofadSkill(skill) && skill.title !== title ? skill.title
    : (fr ? "Dites votre réponse à voix haute avant de l’écrire." : "Say your answer aloud before you type it.");
  return {...meta, skill, eligible, choice: "practice", title, reason,
    label: focus ? (fr ? "Pratique ciblée" : "Start focused practice")
      : (fr ? "Commencer" : "Start practice"), run};
}

function renderPracticeHome() {
  const h = pState.home;
  if (!h) return;
  syncProfileControls(h);
  const curSk = (h.skills || []).find((s) => s.id === h.current_skill_id) || (h.skills || [])[0];
  if (!curSk) return;
  const ep = (h.episodes || []).find((e) => e.episode === curSk.episode && e.cefr_band === curSk.cefr_band);

  const activeSet = h.active_runner?.set;
  pState.runner = h.active_runner || null;
  const revisit = h.skills.find(s => s.id === h.recurring?.skill_id);
  $("ph-review").hidden = !revisit || Boolean(activeSet);
  if (revisit && !activeSet) {
    const n = h.recurring.missed_sets;
    const issue = h.recurring.error_category.replaceAll("_", " ");
    $("ph-review-title").textContent = uiLang === "fr"
      ? `À revoir : ${revisit.title} (${n} séries)`
      : `Review ${revisit.title}: ${issue} in ${n} sets`;
    $("ph-review-rule").textContent = revisit.one_sentence_rule;
  }
  const courseSummary = `${h.mastered_count || 0} mastered · ${h.advanced_count || 0} advanced · ${h.skipped_count || 0} skipped / ${h.total_skills || 0} skills · ${h.total_exercises || 0} exercises`;
  $("ph-eyebrow").textContent = formatEpisodeEyebrow(curSk, ep);
  $("ph-progress-label").textContent = courseSummary;
  const pct = Math.round(((h.mastered_count || 0) + (h.advanced_count || 0)) / Math.max(1, h.total_skills || 1) * 100);
  $("ph-progress-fill").style.width = `${pct}%`;
  const next = nextPractice();
  if ($("practice-home-card").getClientRects().length && !$("recall-dialog").open) offerDecision(next, "home");
  $("ph-title").textContent = next.title;
  $("ph-sub").textContent = next.reason;
  $("btn-practice-continue").textContent = next.label;
  $("btn-practice-continue").onclick = () => runDecision(next, "home");
  $("btn-practice-continue").disabled = false;
  document.querySelectorAll("[data-home-link]").forEach(btn => {
    btn.textContent = `‹ ${uiT("back_to_task", "Back to my next step")}`;
  });
  const chat = h.chat_progress;
  $("ph-chat-progress").hidden = !chat?.topics;
  if (chat?.topics) $("ph-chat-progress").textContent = `From your questions: ${chat.recalled}/${chat.topics} recalled after a day · ${chat.due} due`;
  const dr = h.delayed_retention;
  const drEl = $("ph-delayed-label");
  drEl.style.display = dr?.observations > 0 ? "inline-flex" : "none";
  if (dr?.observations > 0) {
    drEl.textContent = uiLang === "fr"
      ? `${dr.recalled}/${dr.observations} sans aide après au moins 24 h`
      : `${dr.recalled}/${dr.observations} recalled without help after at least 24h`;
  }

  const recallTotal = h.learning_path?.recall_counts?.total_due ?? h.due_reviews_count ?? 0;
  if (recallTotal > 0) {
    $("ph-due-badge").style.display = "inline-flex";
    $("ph-due-badge").textContent = `${recallTotal} due for recall`;
  } else {
    $("ph-due-badge").style.display = "none";
  }
  if ($("ph-meta-recall")) {
    $("ph-meta-recall").style.display = recallTotal > 0 ? "inline-flex" : "none";
    $("ph-meta-recall").textContent = recallTotal > 0 ? `${recallTotal} due recall` : "";
  }
  const streak = h.retrieval_streak;
  if ($("ph-meta-streak")) {
    const showStreak = Boolean(streak && (streak.current_days > 0 || streak.days_last_7 > 0));
    $("ph-meta-streak").style.display = showStreak ? "inline-flex" : "none";
    if (showStreak) {
      $("ph-meta-streak").textContent = streak.current_days > 0
        ? `${streak.current_days}-day recall streak`
        : `${streak.days_last_7} recall days this week`;
      $("ph-meta-streak").title = `${streak.days_last_7} retrieval days in the last 7 · best ${streak.best_days}`;
    }
  }
  renderPracticeTargets(h, next, curSk);
  if ($("strict-publisher-toggle")) {
    $("strict-publisher-toggle").checked = Boolean(pState.home?.profile?.strict_publisher_only);
  }
  if ($("btn-home-mute-speaking")) {
    $("btn-home-mute-speaking").hidden = !next.isOral;
  }
  $("ph-source-drawer").innerHTML = formatSourceHtml(curSk, null);

  // Preserve an open runner during a refresh; a new visit starts on Learn.
  if (h.active_runner && !pState.stayedOnHome) {
    pState.usedHint = false;
    pState.awaitingAdvance = false;
    pState.awaitingSelfCheck = false;
    renderRunner();
  } else {
    showHomeCard();
  }
  if ($("ph-plan")?.open) loadImmersionSummary();
}

$("ph-plan")?.addEventListener("toggle", () => {
  if ($("ph-plan")?.open) loadImmersionSummary();
});

let immersionSummaryState = null;
function renderImmersionCard(summary) {
  immersionSummaryState = summary;
  const totalsEl = $("imm-card-totals");
  const statusEl = $("imm-card-status");
  const badgeEl = $("ph-meta-immersion");
  const spBtn = $("btn-imm-spotify");
  if (!totalsEl || !summary) return;
  const today = Number(summary.today_minutes || 0);
  const week = Number(summary.last_7_days_minutes || 0);
  totalsEl.textContent = uiLang === "fr"
    ? `${today} min aujourd’hui · ${week} min cette semaine`
    : `${today} min today · ${week} min this week`;
  if (badgeEl) {
    badgeEl.style.display = week > 0 ? "inline-flex" : "none";
    badgeEl.textContent = uiLang === "fr" ? `${week} min d’écoute (7 j)` : `${week} min listening (7d)`;
  }
  if (!spBtn) return;
  const spState = summary.spotify_state;
  if (spState === "connected") {
    spBtn.hidden = false;
    spBtn.textContent = uiLang === "fr" ? "Synchroniser Spotify" : "Sync Spotify";
    spBtn.dataset.action = "sync";
    if (statusEl && summary.spotify_last_sync_at) {
      statusEl.textContent = uiLang === "fr" ? "Spotify connecté" : "Spotify connected";
    }
  } else if (spState === "disconnected") {
    spBtn.hidden = false;
    spBtn.textContent = uiLang === "fr" ? "Connecter Spotify" : "Connect Spotify";
    spBtn.dataset.action = "connect";
    if (statusEl) statusEl.textContent = "";
  } else {
    spBtn.hidden = true;
    if (statusEl) {
      statusEl.textContent = uiLang === "fr"
        ? "Spotify prêt dès que les clés API seront configurées."
        : "Spotify sync ready once API keys are configured.";
    }
  }
}

async function loadImmersionSummary() {
  try {
    const res = await fetch("/api/immersion/summary", { credentials: "same-origin" });
    if (!res.ok) return;
    renderImmersionCard(await res.json());
  } catch {
    // Offline or mocked fixture without immersion route: keep silent.
  }
}

async function quickLogImmersion(minutes) {
  const statusEl = $("imm-card-status");
  try {
    const res = await fetch("/api/immersion/log", {
      method: "POST",
      credentials: "same-origin",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ platform: "Podcast FR", title: "French listening", minutes_spent: minutes }),
    });
    if (!res.ok) return;
    renderImmersionCard(await res.json());
    if (statusEl) {
      statusEl.textContent = uiLang === "fr" ? `+${minutes} min ajoutées.` : `Logged +${minutes} min.`;
    }
  } catch {
    if (statusEl) statusEl.textContent = "Could not save listening time.";
  }
}

$("btn-imm-15")?.addEventListener("click", () => quickLogImmersion(15));
$("btn-imm-30")?.addEventListener("click", () => quickLogImmersion(30));
$("btn-imm-spotify")?.addEventListener("click", async () => {
  const btn = $("btn-imm-spotify");
  const statusEl = $("imm-card-status");
  if (btn?.dataset.action === "connect") {
    window.location.href = "/api/immersion/spotify/connect";
    return;
  }
  if (btn) btn.disabled = true;
  if (statusEl) statusEl.textContent = uiLang === "fr" ? "Synchronisation Spotify…" : "Syncing Spotify…";
  try {
    const res = await fetch("/api/immersion/spotify/sync", { method: "POST", credentials: "same-origin" });
    if (res.ok) {
      renderImmersionCard(await res.json());
      if (statusEl) statusEl.textContent = uiLang === "fr" ? "Spotify synchronisé." : "Spotify synced.";
    } else if (statusEl) {
      statusEl.textContent = "Spotify sync unavailable.";
    }
  } finally {
    if (btn) btn.disabled = false;
  }
});

// Strict publisher-verified practice, held-out calibration check, and Québec oral shadowing
const verifiedState = { role: "practice", card: null, releaseId: null, startedAt: 0, shadowingClips: [], shadowIdx: 0 };

async function openVerifiedModal(role) {
  const dlg = $("verified-dialog");
  if (!dlg) return;
  verifiedState.role = role;
  $("verified-title").textContent = role === "holdout"
    ? "Unseen transfer check (Holdout)"
    : role === "shadowing"
      ? "Québec oral shadowing"
      : "Verified publisher practice";
  if (!dlg.open) dlg.showModal();
  if (role === "shadowing") {
    await loadShadowingClips();
  } else {
    await loadNextVerifiedCard(role);
  }
}

async function loadNextVerifiedCard(role) {
  if ($("verified-mute-speaking")) $("verified-mute-speaking").hidden = true;
  const fb = $("verified-feedback");
  if (fb) fb.style.display = "none";
  $("verified-next").hidden = true;
  $("verified-check").hidden = false;
  $("verified-input").hidden = false;
  $("verified-input").value = "";
  $("verified-options").innerHTML = "";
  $("verified-audio").hidden = true;
  $("verified-meta").textContent = "Loading verified item…";
  $("verified-prompt").textContent = "";
  const res = await fetch(`/api/verified/next?role=${encodeURIComponent(role)}`, { credentials: "same-origin" });
  if (!res.ok) { $("verified-meta").textContent = "Could not load verified item."; return; }
  const data = await res.json();
  if (!data.ready || !data.card) {
    $("verified-meta").textContent = role === "holdout"
      ? "No unseen holdout items available for this band yet."
      : "No verified publisher cards published yet.";
    $("verified-check").hidden = true;
    $("verified-input").hidden = true;
    return;
  }
  verifiedState.card = data.card;
  verifiedState.releaseId = data.release_id;
  verifiedState.startedAt = Date.now();
  const c = data.card;
  const originTag = c.origin === "deterministic_derivative"
    ? "Mechanical derivative"
    : c.origin === "publisher_recording"
      ? "Publisher recording"
      : "Publisher original";
  $("verified-meta").textContent = `${c.provenance?.publisher || "Publisher"} · ${originTag} · ${c.qc_level ? c.qc_level.toUpperCase() : "Multi-level"} · ${c.skill} · ${c.validity}`;
  $("verified-instructions").textContent = c.instructions_fr || "";
  $("verified-prompt").textContent = c.prompt_fr || "";
  $("verified-provenance").textContent = `${c.provenance?.publisher || ""} — ${c.provenance?.work || ""} (${c.provenance?.rel_path || ""}, sha256:${c.provenance?.sha256 || ""})`;
  if (c.audio_url) {
    $("verified-audio").src = c.audio_url;
    $("verified-audio").hidden = false;
  }
  if (Array.isArray(c.options) && c.options.length > 0) {
    c.options.forEach((opt) => {
      const b = document.createElement("button");
      b.type = "button";
      b.className = "choice-btn";
      b.textContent = opt;
      b.addEventListener("click", () => {
        $("verified-input").value = opt;
        submitVerifiedCheck();
      });
      $("verified-options").appendChild(b);
    });
  }
  $("verified-input").focus();
}

async function submitVerifiedCheck() {
  const c = verifiedState.card;
  if (!c) return;
  const answer = $("verified-input").value.trim();
  const res = await fetch("/api/verified/check", {
    method: "POST",
    credentials: "same-origin",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({
      card_id: c.id,
      card_version: c.version,
      release_id: verifiedState.releaseId,
      answer,
      elapsed_ms: Math.max(0, Date.now() - verifiedState.startedAt),
    }),
  });
  if (!res.ok) return;
  const out = await res.json();
  const fb = $("verified-feedback");
  fb.style.display = "flex";
  fb.className = "feedback-box " + (out.outcome === "matched" ? "ok" : out.outcome === "unverified_alternative" ? "warn" : "err");
  const expected = (out.expected || []).join(" / ");
  const title = out.outcome === "matched"
    ? "Exact match with publisher key"
    : out.outcome === "unverified_alternative"
      ? "Unverified alternative (no penalty)"
      : "Compare with publisher key";
  fb.innerHTML = `<div class="feedback-title">${title}</div><div class="feedback-body" lang="fr"><strong>Corrigé :</strong> ${escapeHtml(expected)}${out.feedback_fr ? `<br>${escapeHtml(out.feedback_fr)}` : ""}</div>`;
  $("verified-next").hidden = false;
  $("verified-next").focus();
}

async function loadShadowingClips() {
  const fb = $("verified-feedback");
  if (fb) fb.style.display = "none";
  $("verified-input").hidden = true;
  $("verified-options").innerHTML = "";
  $("verified-check").hidden = true;
  const res = await fetch("/api/verified/shadowing", { credentials: "same-origin" });
  if (!res.ok) return;
  const data = await res.json();
  verifiedState.shadowingClips = data.clips || [];
  verifiedState.releaseId = data.release_id || null;
  verifiedState.shadowIdx = 0;
  renderShadowingClip();
}

function renderShadowingClip() {
  const clips = verifiedState.shadowingClips;
  if (!clips.length) {
    $("verified-meta").textContent = "No Québec audio shadowing clips uploaded yet.";
    $("verified-prompt").textContent = "";
    $("verified-audio").hidden = true;
    $("verified-next").hidden = true;
    return;
  }
  const clip = clips[verifiedState.shadowIdx % clips.length];
  $("verified-meta").textContent = `${clip.provenance?.publisher || "Université Laval"} · Clip ${(verifiedState.shadowIdx % clips.length) + 1} / ${clips.length}`;
  $("verified-instructions").textContent = "Listen carefully, repeat aloud mimicking the Québec pronunciation, then click Next.";
  $("verified-prompt").textContent = clip.prompt_fr || "";
  $("verified-provenance").textContent = `${clip.provenance?.publisher || ""} — ${clip.provenance?.rel_path || ""} (sha256:${clip.provenance?.sha256 || ""})`;
  $("verified-audio").src = clip.audio_url || "";
  $("verified-audio").hidden = !clip.audio_url;
  $("verified-next").hidden = false;
  $("verified-next").textContent = "I shadowed it — Next";
  if ($("verified-mute-speaking")) $("verified-mute-speaking").hidden = false;
}

$("btn-home-mute-speaking")?.addEventListener("click", muteSpeakingForSession);
$("verified-mute-speaking")?.addEventListener("click", muteSpeakingForSession);

$("btn-open-verified")?.addEventListener("click", () => openVerifiedModal("practice"));
$("btn-open-holdout")?.addEventListener("click", () => openVerifiedModal("holdout"));
$("btn-open-shadowing")?.addEventListener("click", () => openVerifiedModal("shadowing"));

async function loadVerifiedNotes(q = "") {
  const list = $("verified-notes-list");
  if (!list) return;
  list.textContent = "Loading verified OQLF & SOFAD grammar notes…";
  const qc = pState.home?.profile?.active_qc_level || "";
  const qs = new URLSearchParams();
  if (qc) qs.set("qc", qc);
  if (q.trim()) qs.set("q", q.trim());
  const res = await fetch(`/api/verified/notes?${qs.toString()}`, { credentials: "same-origin" });
  if (!res.ok) { list.textContent = "Could not load reference notes."; return; }
  const data = await res.json();
  const notes = data.notes || [];
  if (!notes.length) { list.textContent = "No matching verified grammar notes yet."; return; }
  list.innerHTML = notes.map((n) => `
    <details style="border:1px solid var(--border);border-radius:8px;padding:0.55rem 0.7rem;background:#fff;">
      <summary style="font-weight:600;cursor:pointer;" lang="fr">${escapeHtml(n.title_fr)} <span class="lesson-note">(${escapeHtml((n.qc_level || "OQLF").toUpperCase())})</span></summary>
      <pre style="white-space:pre-wrap;font-family:inherit;font-size:0.9rem;margin:0.5rem 0 0.35rem;" lang="fr">${escapeHtml(n.body_fr)}</pre>
      <div class="lesson-note" style="font-size:0.78rem;">${escapeHtml(n.provenance?.publisher || "")} — ${escapeHtml(n.provenance?.rel_path || "")} (sha256:${escapeHtml(n.provenance?.sha256 || "")})</div>
    </details>
  `).join("");
}

$("btn-open-notes")?.addEventListener("click", () => {
  const dlg = $("verified-notes-dialog");
  if (dlg && !dlg.open) dlg.showModal();
  loadVerifiedNotes($("verified-notes-search")?.value || "");
});
$("verified-notes-close")?.addEventListener("click", () => $("verified-notes-dialog")?.close());
$("verified-notes-go")?.addEventListener("click", () => loadVerifiedNotes($("verified-notes-search")?.value || ""));
$("verified-notes-search")?.addEventListener("keydown", (e) => {
  if (e.key === "Enter") { e.preventDefault(); loadVerifiedNotes(e.target.value || ""); }
});
$("strict-publisher-toggle")?.addEventListener("change", async (e) => {
  const strict_publisher_only = Boolean(e.target.checked);
  try {
    const res = await apiFetch("/api/curriculum/profile-band", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ strict_publisher_only }),
    });
    if (res.ok && pState.home?.profile) {
      pState.home.profile.strict_publisher_only = strict_publisher_only;
      renderPracticeHome();
    }
  } catch (_) {}
});
$("verified-close")?.addEventListener("click", () => $("verified-dialog")?.close());
$("verified-check")?.addEventListener("click", submitVerifiedCheck);
$("verified-input")?.addEventListener("keydown", (e) => {
  if (e.key === "Enter") {
    e.preventDefault();
    if (!$("verified-next").hidden) $("verified-next").click();
    else submitVerifiedCheck();
  }
});
$("verified-next")?.addEventListener("click", async () => {
  if (verifiedState.role === "shadowing") {
    const clip = verifiedState.shadowingClips[verifiedState.shadowIdx % Math.max(1, verifiedState.shadowingClips.length)];
    if (clip && verifiedState.releaseId) {
      fetch("/api/verified/shadowing/log", {
        method: "POST",
        credentials: "same-origin",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ card_id: clip.id, card_version: clip.version, release_id: verifiedState.releaseId }),
      }).catch(() => {});
    }
    verifiedState.shadowIdx += 1;
    renderShadowingClip();
  } else {
    $("verified-next").textContent = "Next";
    await loadNextVerifiedCard(verifiedState.role);
  }
});


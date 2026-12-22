async function startPractice(skillId, mode, familiar = null, repairId = null, resume = false) {
  if (pState.inFlight) return;
  const active = pState.runner || pState.home?.active_runner;
  if (resume && active?.set) {
    skillId = ownerId(active);
    mode = active.set.mode;
    familiar = active.set.familiar_entry;
  } else if (active?.set) {
    if (ownerId(active) === skillId && mode === "standard") {
      return startPractice(skillId, active.set.mode, null, null, true);
    }
    const owner = pState.home.skills.find(s => s.id === ownerId(active));
    if (!confirm(`Replace your unfinished set on “${owner?.title || active.skill.title}”? Your submitted answers are saved, but you will lose your place.`)) return;
  }
  pState.inFlight = true;
  pState.chatHistory = [];
  pState.chatEpoch += 1;
  try {
    if (!await flushAudioExposures(active?.presentation_id || null)) return;
    const res = await apiFetch("/api/practice/start", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        skill_id: skillId || null,
        mode: mode || "standard",
        familiar: Boolean(familiar),
        repair_id: repairId,
        force_new: !resume && Boolean(skillId && mode && mode !== "standard"),
      }),
    });
    if (!res.ok) {
      const errTxt = (await res.text().catch(() => "")).trim();
      if ($("ph-sub")) {
        $("ph-sub").textContent = errTxt || `Could not open practice set (HTTP ${res.status}).`;
      }
      return;
    }
    const runner = await res.json();
    ++homeRequest; // An earlier Home response cannot replace the new set.
    pState.runner = runner;
    pState.stayedOnHome = false;
    pState.sequenceBandFilter = null;
    pState.usedHint = false;
    pState.awaitingAdvance = false;
    pState.awaitingSelfCheck = false;
    pState.diffRevealed = false;
    switchView("view-practice");
    renderRunner();
  } finally {
    if (decision?.status === "selected") endDecision(false);
    pState.inFlight = false;
  }
}

function renderLearnCard(sk, ex) {
  $("learn-rule").textContent = sk.one_sentence_rule;
  const exBox = $("learn-examples");
  exBox.innerHTML = "";
  (sk.contrasting_examples || []).forEach((ce) => {
    const div = document.createElement("div");
    div.className = "example-box";
    const frHtml = glossifyText(ce.french, {
      sourceRef: sk.source?.par_ici_ref || sk.title,
      context: ce.french,
      isActivePrompt: false,
    });
    div.innerHTML = `<div class="example-fr">${frHtml}</div><div class="example-en">${escapeHtml(ce.gloss_en)}</div>`;
    if (ce.audio) {
      const row = document.createElement("div");
      row.className = "audio-row";
      row.style.marginTop = "0.45rem";
      const btn = document.createElement("button");
      btn.type = "button";
      btn.className = "audio-btn";
      btn.textContent = "Listen";
      btn.addEventListener("click", () => playPracticeAudio(ce.audio, btn, { toggleIfPlaying: true }));
      const sp = document.createElement("span");
      setAudioOriginTag(sp, ce.audio);
      row.appendChild(btn);
      row.appendChild(sp);
      div.appendChild(row);
    }
    exBox.appendChild(div);
  });
  const vStrip = $("learn-vocab-strip");
  vStrip.innerHTML = "";
  const vItems = sk.vocab_audio || [];
  if (vItems.length > 0) {
    vStrip.style.display = "flex";
    vItems.forEach((v) => {
      const chip = document.createElement("button");
      chip.type = "button";
      chip.className = "vocab-chip";
      chip.innerHTML = `▶ ${escapeHtml(v.term)} <span class="gloss">(${escapeHtml(v.gloss_en)})</span>`;
      const tag = document.createElement("span");
      if (setAudioOriginTag(tag, v.audio)) chip.title = `${v.audio.speaker} (${v.audio.license})`;
      chip.appendChild(tag);
      chip.addEventListener("click", () => playPracticeAudio(v.audio, chip));
      vStrip.appendChild(chip);
    });
  } else {
    vStrip.style.display = "none";
  }
  $("learn-bullets").innerHTML = (sk.help_bullets || []).map((b) => `<li>${escapeHtml(b)}</li>`).join("");
  $("learn-source-note").innerHTML = formatSourceHtml(sk, ex);
}

function renderTimetable(cal) {
  const box = $("ex-timetable-box");
  if (!cal) {
    box.style.display = "none";
    box.innerHTML = "";
    return;
  }
  const days = ["Lundi", "Mardi", "Mercredi", "Jeudi", "Vendredi"];
  const periods = ["Avant-midi", "Après-midi"];
  let html = `<div style="font-size:0.86rem;font-weight:700;margin-bottom:0.2rem;">${escapeHtml(cal.title)}</div>
    <div style="font-size:0.78rem;color:var(--muted);margin-bottom:0.4rem;">${escapeHtml(cal.subtitle)}</div>
    <div class="timetable-swipe-hint">Swipe horizontally to view all days →</div>
    <div class="timetable-wrap"><table class="timetable-table"><thead><tr><th>Moment</th>${days.map((d) => `<th>${d}</th>`).join("")}</tr></thead><tbody>`;
  periods.forEach((per) => {
    html += `<tr><th>${per}</th>`;
    days.forEach((day) => {
      const slot = (cal.slots || []).find((s) => s.day === day && s.period === per);
      if (!slot) {
        html += "<td>—</td>";
      } else {
        const cls = slot.is_free ? "slot-free" : "slot-busy";
        html += `<td class="${cls}"><div style="font-size:0.74rem;color:var(--muted);">${escapeHtml(slot.time)}</div><div>${escapeHtml(slot.activity)}</div></td>`;
      }
    });
    html += "</tr>";
  });
  html += "</tbody></table></div>";
  box.innerHTML = html;
  box.style.display = "block";
}

function runnerProgress(set) {
  const items = set.slots.filter((s) => !s.is_review && !s.is_requeued_error && !s.is_remediation);
  const passed = items.filter((s) => s.first_attempt_independent_pass && !s.hint_used_before_first &&
    !s.self_assessed_only && !s.is_uncertain);
  const sentences = new Set(passed.filter((s) => s.task_type === "independent_sentence" && s.feature_tag !== "dictation").map((s) => s.exercise_id));
  return { total: items.length, unaided: passed.length, sentences: sentences.size };
}

function updateRunnerProgress(set) {
  const { total, unaided, sentences } = runnerProgress(set);
  const delayed = set.mode === "delayed_review";
  const goal = set.mode === "test_out" ? total : Math.ceil(total * 0.8);
  $("runner-indep-label").textContent = `${uiT("unaided_label", "Unaided")}: ${unaided}/${total}${delayed ? "" : ` · ${uiT("goal_label", "Goal")}: ${goal}`}`;
  $("runner-sentence-label").textContent = delayed ? uiT("delayed_review", "Delayed review")
    : set.eligible_independent_count < 2 ? uiT("writing_pending", "Writing mastery pending · too few prompts")
    : `${uiT("independent_sentences_label", "Independent sentences")}: ${sentences} · ${uiT("goal_label", "Goal")}: 2`;
  $("runner-sentence-label").style.display = !delayed && set.eligible_independent_count < 2 ? "none" : "";
}

function canEarlyAdvanceNow(set) {
  return set && (set.familiar_entry || set.mode === "test_out") && runnerProgress(set).sentences >= 2;
}

// One permutation per set/slot attempt, including across retries and reloads.
function orderedChoices(choices, set, slot) {
  const ordered = choices.slice();
  let seed = 2166136261;
  for (const ch of `${set.set_id}:${slot.slot_id}:${slot.exercise_id}`) {
    seed = Math.imul(seed ^ ch.charCodeAt(0), 16777619);
  }
  for (let i = ordered.length - 1; i > 0; i--) {
    seed = (Math.imul(1664525, seed) + 1013904223) >>> 0;
    const j = Math.floor((seed / 4294967296) * (i + 1));
    [ordered[i], ordered[j]] = [ordered[j], ordered[i]];
  }
  return ordered;
}

// Active time is an estimate: cap quiet gaps at 30 s, pause during
// requests and interruptions. Only counters leave the runner.
let attemptClock = null;
function tickAttempt() {
  const c = attemptClock;
  if (!c || c.last == null) return;
  const now = Math.round(performance.now());
  const gap = Math.max(0, now - c.last);
  c.last = now;
  if (gap > 30000) c.interruptions++;
  const ms = Math.min(30000, gap, 3600000 - c.active);
  c.active += ms;
  if (c.reading) c.feedback += ms;
}
function snapshotAttempt(status) {
  const c = attemptClock;
  if (!c || c.revision >= 1000) return;
  recordObservation({id:c.id, revision:++c.revision, kind:"exercise", status,
    skill_id:c.skill, exercise_id:c.exercise, decision_id:c.decision,
    active_ms:c.active, feedback_ms:c.feedback, interruptions:Math.min(100,c.interruptions),
    first_input_ms:c.input, assistance_ms:c.assistance, help_kind:c.helpKind,
    repair_action:c.repair, repair_ms:c.repairMs, hide_ms:c.hideMs,
    lab_shown:c.labShown, lab_spoken:c.labSpoken, lab_spelled:c.labSpelled,
    hint_ms:c.hint, revisions:c.edits, check_edits:c.checkEdits, replays:c.replays});
}
// Only record controls actually displayed on the current presentation.
// Snapshots already queued for delivery must keep their own revision.
function labShown(flag) {
  const c = attemptClock;
  if (c && !c.labShown?.[flag]) c.labShown = {...c.labShown, [flag]:true};
}
// Relative to the initial check, excluding request time. Only the first
// response to the feedback matters, even if a retry later shows the key.
function observeRepair(action) {
  const c = attemptClock;
  if (!c?.checked) return;
  tickAttempt();
  c.repair ??= action;
  c.repairMs ??= c.active - c.checkedAt;
}
function pauseAttempt() {
  if (attemptClock?.last == null) return;
  tickAttempt();
  attemptClock.last = null;
  attemptClock.interruptions++;
  snapshotAttempt(attemptClock.checked ? "checked" : "open");
}
function resumeAttempt() {
  if (attemptClock && attemptClock.last == null && !attemptClock.waiting &&
      !document.hidden && !$("note-dialog").open && $("practice-runner-card").getClientRects().length) {
    attemptClock.last = Math.round(performance.now());
  }
}
function finishAttempt(completed = false) {
  if (!attemptClock) return;
  tickAttempt();
  snapshotAttempt(attemptClock.checked ? (completed ? "completed" : "checked") : "abandoned");
  attemptClock = null;
}
function observeEdit(e) {
  if (pState.rewrite || pState.partBuild) return;
  cancelPendingBuild();
  // A comparison applies only to the draft that was checked.
  if ((practiceLab.self_check_diff || $("model-answer-card")?.querySelector(".self-check-compare")) &&
      pState.awaitingSelfCheck &&
      e.target.value !== pState.lastCheckedInput) {
    pState.awaitingSelfCheck = false;
    $("ex-feedback-box").style.display = "none";
    if (pState.lastGrade?.model_answer || pState.lastGrade?.expected_primary)
      void persistAssist({revealed_solution:true}, e.target.value, "solution");
  }
  syncPeekGuard(e.target.value);
  const c = attemptClock;
  if (!c || c.waiting || pState.awaitingAdvance) return;
  tickAttempt();
  c.reading = false;
  if (!c.checked && e.target.value.trim()) c.input ??= c.active;
  // Count a deletion run or replacement as one revision, not each letter.
  const deleting = e.inputType?.startsWith("delete");
  if ((deleting && !c.deleting) || e.inputType === "insertReplacementText" ||
      (!deleting && !e.isComposing && c.length > 0 && e.target.value.length <= c.length)) {
    c.edits = Math.min(500, c.edits + 1);
  }
  c.deleting = deleting;
  c.length = e.target.value.length;
}
document.addEventListener("visibilitychange", () => {
  if (document.hidden) pauseAttempt();
  else resumeAttempt();
});
window.addEventListener("pagehide", pauseAttempt);
window.addEventListener("pageshow", resumeAttempt);

function setPeekHidden(hidden) {
  // An explicitly requested transcript is assisted help, not a prompt.
  ["ex-prompt", "ex-sentence-box", "ex-cue-box"].forEach((id) => {
    const el = $(id);
    if (!el) return;
    const conceal = hidden && !(id === "ex-cue-box" && $("btn-ex-toggle-transcript").style.display !== "none");
    el.classList.toggle("peek-hidden", conceal);
    if (conceal) el.setAttribute("aria-hidden", "true");
    else el.removeAttribute("aria-hidden");
  });
}

function syncPeekGuard(value) {
  const hide = Boolean(
    practiceLab.peek_guard && pState.runner && !pState.awaitingAdvance &&
    pState.runner.set && !pState.runner.set.slots?.[pState.runner.set.current_idx]?.completed &&
    String(value || "").trim().length > 0
  );
  if (hide) labShown("peek_guard");
  setPeekHidden(hide);
}

function diffWordTokens(learner, model) {
  const clean = text => String(text || "").normalize("NFC").trim().split(/\s+/).filter(Boolean);
  const left = clean(learner), right = clean(model);
  // Long pasted text falls back to the ordinary model card.
  if (left.length > 256 || right.length > 256) return {left:[], right:[]};
  const key = word => word.replace(/[’‘]/gu, "'").replace(/[.,!?;:…]+$/u, "").toLowerCase();
  const a = left.map(key), b = right.map(key);
  const dp = Array.from({ length: left.length + 1 }, () => Array(right.length + 1).fill(0));
  for (let i = left.length - 1; i >= 0; i--) {
    for (let j = right.length - 1; j >= 0; j--) {
      dp[i][j] = a[i] === b[j]
        ? dp[i + 1][j + 1] + 1 : Math.max(dp[i + 1][j], dp[i][j + 1]);
    }
  }
  const leftOut = [], rightOut = [];
  let i = 0, j = 0;
  while (i < left.length || j < right.length) {
    if (i < left.length && j < right.length &&
        a[i] === b[j]) {
      leftOut.push({ text: left[i], kind: "equal" });
      rightOut.push({ text: right[j], kind: "equal" });
      i++; j++;
    } else if (j >= right.length || (i < left.length && dp[i + 1][j] >= dp[i][j + 1])) {
      leftOut.push({ text: left[i++], kind: "wrong" });
    } else {
      rightOut.push({ text: right[j++], kind: "missing" });
    }
  }
  return { left: leftOut, right: rightOut };
}

function selfCheckCompareHtml(learner, model) {
  if (!learner || !model) return "";
  const diff = diffWordTokens(learner, model);
  const changed = [...diff.left, ...diff.right].some((part) => part.kind !== "equal");
  if (!changed) return "";
  const row = (label, parts) => `<div class="self-check-row"><strong>${escapeHtml(label)}</strong>
    <div class="diff-line" lang="fr">${parts.map((part) =>
      `<span class="diff-seg ${part.kind}">${escapeHtml(part.text)}</span>`).join(" ")}</div></div>`;
  return `<div class="self-check-compare">
    ${row(uiLang === "fr" ? "Votre formulation" : "Your wording", diff.left)}
    ${row(uiLang === "fr" ? "Réponse modèle" : "Model answer", diff.right)}
  </div>`;
}

function openSpeakGate(correction, onContinue) {
  const dialog = $("speak-gate-dialog");
  if (dialog.open) return;
  $("speak-gate-correction").textContent = correction;
  $("speak-gate-title").textContent = uiLang === "fr" ? "Dites la correction à voix haute" : "Say the correction aloud";
  $("speak-gate-text").textContent = uiLang === "fr"
    ? "Lisez la correction, puis réessayez de mémoire. Aucun enregistrement."
    : "Read it aloud, then try from memory. No audio is recorded.";
  $("speak-gate-continue").textContent = uiLang === "fr" ? "Je l’ai dit — continuer" : "I said it — continue";
  $("speak-gate-close").textContent = uiLang === "fr" ? "Passer à l’écrit" : "Skip speaking";
  let done = false;
  const finish = (go) => {
    if (done) return;
    done = true;
    if (dialog.open) dialog.close();
    if (go && onContinue) onContinue();
  };
  $("speak-gate-continue").onclick = () => {
    if (attemptClock) attemptClock.labSpoken = true;
    finish(true);
  };
  $("speak-gate-close").onclick = () => finish(true);
  dialog.oncancel = (ev) => { ev.preventDefault(); finish(false); };
  dialog.showModal();
  labShown("speak_gate");
  $("speak-gate-continue").focus();
}

function renderRunner() {
  const r = pState.runner;
  if (!r || !r.set || !r.exercise || !r.skill) return;
  startedDecision(r.set.set_id);
  setPeekHidden(false);
  pState.spellingRepeatPending = null;
  pState.rewrite = null;
  pState.partBuild = null;
  pState.pendingPartBuild = null;
  showPracticeActionError("");
  $("runner-exercise-stage").classList.remove("spelling-pending");
  $("btn-ex-check").disabled = false;
  $("btn-ex-defer-advance").disabled = false;
  resetPracticeAudio();
  showRunnerCard();
  $("runner-options").open = false;
  const set = r.set;
  const sk = r.skill;
  pState.home.active_runner = r;
  const ex = r.exercise;
  const slot = set.slots[set.current_idx];
  const key = `${set.set_id}:${slot.slot_id}:${ex.id}:${r.presentation_id || "legacy"}`;
  if (attemptClock && attemptClock.key !== key) finishAttempt();
  $("btn-runner-context").hidden = hasListeningHint(r) && !slot.completed && ["test_out","delayed_review"].includes(set.mode);
  $("btn-runner-context").textContent = hasListeningHint(r)
    ? (slot.completed ? uiT("review_btn", "Review") : uiT("hint", "Hint"))
    : isSofadSkill(sk) ? (set.intro_dismissed ? uiT("textbook_hint", "Textbook (hint)") : uiT("read_lesson", "Read lesson")) : uiT("context", "Context");
  const total = set.slots.length;

  pState.assistance = {
    exposed_choices: Boolean(slot?.assistance?.exposed_choices),
    used_choice_selection: Boolean(slot?.assistance?.used_choice_selection),
    used_hint_or_example: Boolean(slot?.assistance?.used_hint_or_example),
    used_chat_target_reveal: Boolean(slot?.assistance?.used_chat_target_reveal),
    revealed_solution: Boolean(slot?.assistance?.revealed_solution),
    audio_replays: Number(slot?.assistance?.audio_replays || 0),
  };
  pState.usedHint = pState.assistance.used_hint_or_example;
  pState.choicesVisible = pState.assistance.exposed_choices;
  pState.diffRevealed = false;
  pState.lastGrade = null;
  pState.lastCheckedInput = "";
  pState.repair = null;
  pState.rewrite = null;
  pState.lastRewrite = null;
  pState.pendingRewrite = false;
  pState.spellingRetry = null;
  const savedRepeat = readRepeatState();
  if (savedRepeat && (!practiceLab.spelling_loop || savedRepeat.slot !== repeatSlotKey(r))) {
    clearRepeatState();
  } else if (practiceLab.spelling_loop && savedRepeat?.phase === "pending" &&
             savedRepeat.slot === repeatSlotKey(r) && !slot.completed) {
    const restoredWord = repeatWords(r)[savedRepeat.index];
    if (restoredWord) pState.spellingRetry = restoredWord;
  }
  pState.lastUpdate = null;
  pState.explanation = null;
  pState.explanationFr = null;
  pState.chatEpoch += 1;
  pState.chatHistory = [];
  pState.chatOpen = false;
  $("ex-chat-messages").innerHTML = "";
  $("ex-chat-drawer").style.display = "none";
  $("ex-chat-input").value = "";
  $("chat-plan").textContent = "";
  $("chat-practice").disabled = $("btn-ex-chat-send").disabled = false;
  updateAssistBadge();

  $("runner-step-label").textContent = `${set.current_idx + 1} / ${total}`;
  updateRunnerProgress(set);
  $("runner-progress-fill").style.width = `${Math.round((set.current_idx / Math.max(1, total)) * 100)}%`;
  $("runner-source-drawer").innerHTML = formatSourceHtml(sk, ex);
  $("runner-source-drawer").style.display = "none";
  closeRunnerContext();
  if (isSofadSkill(sk) && !hasListeningHint(r)) fetchSofadReadings(sk.episode).catch(() => {});

  renderLearnCard(sk, ex);
  const ref = workbookRef(r);
  const firstPlural = ref?.sa === 1 && ref.page === 22 && !set.familiar_entry && !slot.held_out &&
    ["standard","targeted"].includes(set.mode) && !slot.is_review && !slot.is_remediation &&
    !slot.is_requeued_error && !slot.first_attempt_done && !slot.current_draft &&
    !localStorage.getItem("guided:sa1:plural") && !sessionStorage.getItem("plural-skip:" + set.set_id);
  $("practice-runner-card").classList.toggle("teaching", !set.intro_dismissed || firstPlural);
  if (!set.intro_dismissed || firstPlural) {
    $("runner-learn-card").style.display = "block";
    $("runner-exercise-stage").style.display = "none";
    guideIntro(r);
    return;
  }
  $("runner-learn-card").style.display = "none";
  $("guided-lesson").replaceChildren();
  $("guided-lesson").hidden = $("learn-workbook").hidden = true;
  $("learn-default").hidden = false;
  $("btn-start-after-learn").textContent = "Back to my answer";
  $("btn-start-after-learn").className = "btn";
  $("runner-exercise-stage").style.display = "block";

  $("ex-stage-badge").textContent = stageLabel(ex.stage, slot);
  const origEl = $("ex-origin-badge");
  origEl.textContent = originLabel(ex.origin);
  origEl.className = `origin-badge ${ex.origin}`;

  // Show Listen button in prompt bar ONLY when non-spoiling prompt_audio exists
  const listenBtn = $("btn-ex-listen");
  $("btn-audio-speed").hidden = !ex.prompt_audio;
  const promptTag = $("ex-prompt-audio-tag");
  if (ex.prompt_audio) {
    listenBtn.style.display = "inline-flex";
    promptTag.style.display = "inline";
    setAudioOriginTag(promptTag, ex.prompt_audio);
  } else {
    listenBtn.style.display = "none";
    promptTag.style.display = "none";
  }

  renderTimetable(r.calendar);
  const promptText = exercisePromptText(ex);
  $("ex-prompt").textContent = ex.feature_tag === "listen_gap"
    ? uiT("listen_typing_prompt", "Listen. Type the missing part or the whole sentence.")
    : ex.feature_tag === "sound_pair" ? `${promptText} ${uiT("sound_pair_note", "A space between words is enough.")}` : promptText;

  if (ex.sentence_before != null || ex.sentence_after != null) {
    const fullCtx = `${ex.sentence_before || ""} ___ ${ex.sentence_after || ""}`.trim();
    const gOpts = { sourceRef: ex.source_note || sk.title, context: fullCtx, isActivePrompt: true };
    $("ex-sentence-box").style.display = "block";
    const displayPart = s => ex.feature_tag === "listen_gap" ? (s || "").replaceAll("- ", "-") : s || "";
    $("ex-sentence-box").innerHTML = `${glossifyText(displayPart(ex.sentence_before), gOpts)}<span class="blank-pill">___</span>${glossifyText(displayPart(ex.sentence_after), gOpts)}`;
  } else {
    $("ex-sentence-box").style.display = "none";
  }

  const transcriptBtn = $("btn-ex-toggle-transcript");
  if (ex.cue) {
    const concealAudioTranscript = Boolean(
      ex.prompt_audio &&
        (ex.cue.startsWith("Invitation audio:") ||
          ex.cue.startsWith("Audio SOFAD:") ||
          ex.cue.startsWith("Dialogue SOFAD:"))
    );
    const disallowTranscript = set.mode === "test_out" || set.mode === "delayed_review";
    $("ex-cue-box").textContent = ex.cue;
    if (concealAudioTranscript && disallowTranscript) {
      $("ex-cue-box").style.display = "none";
      transcriptBtn.style.display = "none";
    } else if (concealAudioTranscript) {
      $("ex-cue-box").style.display = "none";
      transcriptBtn.style.display = "inline-block";
      transcriptBtn.textContent = uiT("show_transcript", "Show transcript");
      transcriptBtn.onclick = async () => {
        if (pState.rewrite || pState.partBuild) return;
        const showing = $("ex-cue-box").style.display !== "none";
        $("ex-cue-box").style.display = showing ? "none" : "block";
        transcriptBtn.textContent = showing ? uiT("show_transcript", "Show transcript") : uiT("hide_transcript", "Hide transcript");
        if (!showing) {
          await persistAssist({ used_hint_or_example: true }, undefined, "transcript");
        }
        focusPracticeInput();
      };
    } else {
      $("ex-cue-box").style.display = "block";
      transcriptBtn.style.display = "none";
    }
  } else {
    $("ex-cue-box").style.display = "none";
    transcriptBtn.style.display = "none";
  }

  const choicesRow = $("ex-choices-row");
  const showChoicesBtn = $("btn-ex-show-choices");
  choicesRow.innerHTML = "";
  if ((ex.choices || []).length > 0) {
    orderedChoices(ex.choices, set, slot).forEach((ch, idx) => {
      const b = document.createElement("button");
      b.type = "button";
      b.className = "choice-btn";
      b.textContent = `${idx + 1}. ${ch}`;
      b.addEventListener("click", async () => {
        const inp = activeInputEl();
        if (inp.readOnly || pState.inFlight || pState.rewrite || pState.partBuild) return;
        inp.value = ch;
        await persistAssist({ exposed_choices: true, used_choice_selection: true }, ch);
        submitCheck();
      });
      choicesRow.appendChild(b);
    });
    if (pState.choicesVisible) {
      choicesRow.style.display = "flex";
      showChoicesBtn.style.display = "none";
    } else {
      choicesRow.style.display = "none";
      showChoicesBtn.style.display = "inline-block";
    }
  } else {
    choicesRow.style.display = "none";
    showChoicesBtn.style.display = "none";
  }

  if ($("btn-ex-show-choices")) $("btn-ex-show-choices").textContent = uiT("show_choices", "Show choices");
  if ($("btn-ex-listen") && $("btn-ex-listen").style.display !== "none") $("btn-ex-listen").textContent = uiT("replay_audio", "Replay (Esc)");
  const textInp = $("ex-text-input");
  const areaInp = $("ex-textarea-input");
  const savedDraft = slot?.current_draft || "";
  textInp.placeholder = uiT("type_answer_placeholder", "Type your French answer…");
  areaInp.placeholder = uiT("type_response_placeholder", "Write your French response…");
  if (ex.kind === "timetable_task") {
    textInp.style.display = "none";
    areaInp.style.display = "block";
    areaInp.value = savedDraft;
  } else {
    areaInp.style.display = "none";
    textInp.style.display = "block";
    textInp.value = savedDraft;
  }

  if (pState.assistance.used_hint_or_example && ex.hint && set.mode !== "test_out") {
    $("ex-hint-box").textContent = exerciseHintText(ex);
    $("ex-hint-box").style.display = "block";
  } else {
    $("ex-hint-box").style.display = "none";
    $("ex-hint-box").textContent = "";
  }
  $("ex-feedback-box").style.display = "none";
  $("ex-feedback-box").innerHTML = "";
  $("btn-ex-reveal").style.display = "none";
  $("btn-ex-reveal").textContent = "";
  $("btn-ex-hint").style.display = set.mode === "test_out" || !ex.hint || hasListeningHint(r) ? "none" : "inline-block";
  syncHintButton();
  $("btn-ex-defer-advance").style.display = canEarlyAdvanceNow(set) ? "inline-block" : "none";
  pState.awaitingAdvance = Boolean(slot.completed);
  activeInputEl().readOnly = pState.awaitingAdvance;
  $("btn-ex-check").textContent = slot.completed ? uiT("next", "Next") : uiT("check", "Check");
  pState.awaitingSelfCheck = false;
  if (!attemptClock && r.presentation_id && !slot.completed && !slot.first_attempt_done) {
    attemptClock = {key, id:r.presentation_id, revision:0, skill:slot.skill_id || sk.id,
      exercise:ex.id, decision:decisionSet === set.set_id ? decision.id : undefined,
      active:0, feedback:0, edits:0, replays:0, length:savedDraft.length,
      interruptions:savedDraft || anyAssisted(pState.assistance) || document.hidden ? 1 : 0,
      remedial:slot.is_remediation || slot.is_requeued_error};
    snapshotAttempt("open");
  }
  resumeAttempt();
  textInp.oninput = areaInp.oninput = observeEdit;
  syncPeekGuard(savedDraft);
  if (slot.completed && practiceLab.spelling_loop && restoreSpellingRepeat(r)) return;
  if (slot.retry_arm && !slot.completed) {
    // Resuming the slot must never submit a fresh check to recover feedback.
    pState.lastCheckedInput = savedDraft;
    void renderFeedback({expected_primary:ex.accepted?.[0] || ex.model_answer,
      repair_clue:uiLang === "fr" ? "Corrigez votre réponse de mémoire." : "Try correcting your answer from memory."});
    return;
  }
  if (pState.autoPlayCorrect && ex.prompt_audio) {
    playPracticeAudio(ex.prompt_audio, $("btn-ex-listen"), { auto:true, role:"prompt" });
  }
  focusPracticeInput();
}

async function dismissLearnCard() {
  if (!pState.runner || pState.inFlight) return;
  if ($("runner-exercise-stage").style.display !== "none") {
    $("runner-learn-card").style.display = "none";
    focusPracticeInput();
    return;
  }
  const set = pState.runner.set;
  if (workbookRef(pState.runner)?.page === 22) sessionStorage.setItem("plural-skip:" + set.set_id, "1");
  if (set.intro_dismissed) return renderRunner();
  pState.inFlight = true;
  try {
    const res = await apiFetch("/api/practice/advance", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ dismiss_intro: true, set_id: pState.runner.set.set_id,
        presentation_id: pState.runner.presentation_id, slot_index: pState.runner.set.current_idx }),
    });
    if (!res.ok) return;
    pState.runner = await res.json();
    renderRunner();
  } finally {
    pState.inFlight = false;
  }
}

function showPracticeActionError(message) {
  const status = $("practice-action-status");
  if (!status) return;
  status.textContent = message || "";
  status.style.display = message ? "block" : "none";
}

function normalizeRewriteAnswer(text) {
  const compact = String(text || "").normalize("NFC").replace(/[’‘]/g, "'")
    .replace(/\s+/g, " ").trim().replace(/\s+([?!;:.,…])/g, "$1").toLowerCase();
  // Punctuation spacing is not the learning target here; keep
  // punctuation-only keys such as « ? » instead of emptying them.
  return compact.replace(/[.,;:!?…«»"()]/g, " ").replace(/\s+/g, " ").trim() || compact;
}

function rewriteCandidates(grade, repair) {
  const ex = pState.runner?.exercise || {};
  const forms = new Set();
  const add = (value) => {
    if (typeof value === "string" && value.trim()) forms.add(normalizeRewriteAnswer(value));
  };
  if (repair) add(`${repair.before || ""}${repair.target || ""}${repair.after || ""}`);
  if (grade?.expected_primary) add(grade.expected_primary);
  const accepted = [...(ex.accepted || []), ...(ex.quebec_accepted || []).map((v) => v.text)];
  const hasContext = ex.sentence_before != null || ex.sentence_after != null;
  for (const form of accepted) {
    add(form);
    if (hasContext) add(`${ex.sentence_before || ""}${form}${ex.sentence_after || ""}`);
  }
  return forms;
}

function memoryRewriteLabel() {
  return uiLang === "fr" ? "Réécrire de mémoire" : "Rewrite from memory";
}

// One text-free receipt per nonempty check. The presentation changes on
// resume; the server links it back to the missed slot, never to a new grade.
function recordCorrection(stage, matched, part) {
  const runner = pState.runner;
  if (!runner?.presentation_id) return;
  runner.correctionSequence = (runner.correctionSequence || 0) + 1;
  recordObservation({
    kind:"correction", id:newObservationId(), revision:1,
    presentation_id:runner.presentation_id, sequence:runner.correctionSequence,
    stage, part, status:matched ? "matched" : "missed",
  });
}

function startRewritePractice(grade, repair) {
  if (!pState.runner?.exercise) return;
  showPracticeActionError("");
  pState.partBuild = null;
  const moveOn = Boolean(pState.pendingRewrite || pState.awaitingAdvance || pState.pendingPartBuild?.moveOn);
  pState.pendingRewrite = false;
  pState.pendingPartBuild = null;
  const candidates = rewriteCandidates(grade, repair);
  const target = repair ? `${repair.before || ""}${repair.target || ""}${repair.after || ""}`
    : (grade?.expected_primary || pState.runner.exercise.accepted?.[0] || "");
  if (target) candidates.add(normalizeRewriteAnswer(target));
  if (!candidates.size) return;
  const rw = { candidates, target, moveOn, stage:moveOn ? "rewrite_hidden" : "rewrite_visible" };
  pState.rewrite = rw;
  pState.lastRewrite = rw;
  pState.awaitingAdvance = false;
  const inp = activeInputEl();
  inp.readOnly = false;
  inp.value = "";
  $("btn-ex-check").textContent = uiLang === "fr" ? "Vérifier la réécriture" : "Check rewrite";
  const rewriteBtn = $("btn-rewrite-answer");
  if (rewriteBtn) rewriteBtn.style.display = "none";
  const editBtn = $("btn-rewrite-edit");
  if (editBtn) editBtn.style.display = "none";
  for (const sel of ["#retry-memory", "#rehearse-parts", "[data-own-sentence]"]) {
    const el = $("ex-feedback-box").querySelector(sel);
    if (el) el.style.display = "none";
  }
  const skip = $("btn-ex-reveal");
  skip.style.display = "inline-block";
  skip.textContent = uiLang === "fr" ? "Passer la réécriture →" : "Skip rewrite →";
  const fb = $("ex-feedback-box");
  if (moveOn) {
    fb.replaceChildren();
    $("ex-hint-box").style.display = "none";
    $("ex-cue-box").style.display = "none";
    closeRunnerContext();
  }
  fb.querySelector("details.sentence-whole")?.setAttribute("open", "");
  let status = $("rewrite-status");
  if (!status) {
    status = document.createElement("div");
    status.id = "rewrite-status";
    status.className = "lesson-note";
    status.setAttribute("role", "status");
    fb.appendChild(status);
  }
  status.style.color = "";
  status.textContent = moveOn ? memoryRewritePrompt() : uiLang === "fr"
    ? "Réécrivez la correction ci-dessus, puis vérifiez."
    : "Rewrite the correction above, then check your answer.";
  syncPeekGuard("");
  inp.focus();
}

function memoryRewritePrompt() {
  return uiLang === "fr"
    ? "Réécrivez la correction de mémoire, puis appuyez sur Entrée."
    : "Type the correction from memory, then press Enter.";
}

function finishRewritePractice() {
  const rw = pState.rewrite;
  if (!rw) return;
  pState.rewrite = null;
  const inp = activeInputEl();
  const status = $("rewrite-status");
  if (status) {
    status.textContent = rw.moveOn
      ? (uiLang === "fr"
        ? "Réécriture réussie. Continuez lorsque vous êtes prêt."
        : "Rewrite correct. Continue when you are ready.")
      : (uiLang === "fr"
        ? "Réécriture réussie. Cliquez sur Réessayer pour vérifier votre réponse."
        : "Rewrite correct. Press Try again to check your answer.");
    status.style.color = "#234b38";
  }
  if (rw.moveOn) {
    pState.awaitingAdvance = true;
    inp.readOnly = true;
    $("btn-ex-check").textContent = uiT("continue", "Continue");
    $("btn-ex-reveal").style.display = "none";
    $("btn-ex-reveal").textContent = uiT("move_on_arrow", "Move on →");
    let edit = $("btn-rewrite-edit");
    if (!edit) {
      edit = document.createElement("button");
      edit.type = "button";
      edit.id = "btn-rewrite-edit";
      edit.className = "btn";
      edit.style.marginLeft = "0.5rem";
      edit.addEventListener("click", editRewritePractice);
      status?.after(edit);
    }
    edit.style.display = "inline-flex";
    edit.textContent = uiLang === "fr" ? "Modifier" : "Edit";
    $("btn-ex-check").focus();
  } else {
    pState.awaitingAdvance = false;
    inp.readOnly = false;
    $("btn-ex-check").textContent = uiT("try_again", "Try again");
    $("btn-ex-reveal").textContent = uiT("move_on_arrow", "Move on →");
    const edit = $("btn-rewrite-edit");
    if (edit) edit.style.display = "none";
    focusPracticeInput();
  }
}

function editRewritePractice() {
  const rw = pState.lastRewrite;
  const inp = activeInputEl();
  if (!rw || !inp) return;
  rw.stage = "edit";
  pState.rewrite = rw;
  pState.awaitingAdvance = false;
  inp.readOnly = false;
  $("btn-ex-check").textContent = uiLang === "fr" ? "Vérifier la réécriture" : "Check rewrite";
  const edit = $("btn-rewrite-edit");
  if (edit) edit.style.display = "none";
  $("btn-ex-reveal").style.display = "inline-block";
  $("btn-ex-reveal").textContent = uiLang === "fr" ? "Passer la réécriture →" : "Skip rewrite →";
  const status = $("rewrite-status");
  if (status) {
    status.style.color = "";
    status.textContent = uiLang === "fr"
      ? "Modifiez la réécriture, puis vérifiez."
      : "Edit the rewrite, then check it.";
  }
  focusPracticeInput();
  try { inp.setSelectionRange(inp.value.length, inp.value.length); } catch (_) {}
}

function checkRewritePractice() {
  const rw = pState.rewrite;
  if (!rw) return;
  const inp = activeInputEl();
  const status = $("rewrite-status");
  const value = normalizeRewriteAnswer(inp.value);
  if (!value) {
    if (status) status.textContent = uiLang === "fr"
      ? "Écrivez la correction, puis vérifiez." : "Type the correction, then check.";
    focusPracticeInput();
    return;
  }
  const matched = rw.candidates.has(value);
  recordCorrection(rw.stage, matched);
  if (matched) {
    finishRewritePractice();
    return;
  }
  if (rw.moveOn) {
    pState.rewrite = null;
    pState.pendingRewrite = true;
    inp.readOnly = true;
    const fb = $("ex-feedback-box");
    fb.className = "feedback-box warn";
    fb.innerHTML = `<div id="rewrite-status" role="status">${uiLang === "fr"
      ? "Pas encore. Relisez la correction, puis appuyez sur Entrée pour réessayer."
      : "Not quite. Review the correction, then press Enter to try again."}</div>
      <div class="sentence-repair" lang="fr">${escapeHtml(rw.target)}</div>`;
    $("btn-ex-check").textContent = memoryRewriteLabel();
    $("btn-ex-check").focus();
    return;
  }
  if (status) {
    status.style.color = "#6f2a24";
    status.textContent = uiLang === "fr"
      ? "Pas encore — comparez avec la correction et réessayez."
      : "Not quite — compare with the correction above and try again.";
  }
  focusPracticeInput();
}

function cancelPendingBuild() {
  if (!pState.pendingPartBuild || pState.pendingPartBuild.moveOn) return;
  pState.pendingPartBuild = null;
  $("btn-ex-check").textContent = uiT("try_again", "Try again");
}

function hidePartBuildCue() {
  const pb = pState.partBuild;
  if (!pb || pb.cueHidden) return;
  pb.cueHidden = true;
  renderPartBuildStage();
}

function renderPartBuildStage(statusMsg = null, isError = false) {
  const pb = pState.partBuild;
  if (!pb) return;
  const fr = uiLang === "fr";
  const isWhole = pb.stageIdx >= pb.parts.length;
  const stageText = isWhole ? pb.target : pb.parts[pb.stageIdx];
  const heading = isWhole
    ? (fr ? "Phrase complète de mémoire" : "Whole sentence from memory")
    : (fr
      ? `Partie ${pb.stageIdx + 1} sur ${pb.parts.length} — Observez, puis cliquez dans le champ`
      : `Part ${pb.stageIdx + 1} of ${pb.parts.length} — Study, then click the box`);
  const defaultStatus = pb.cueHidden
    ? (fr ? "Écrivez de mémoire, puis appuyez sur Entrée." : "Type from memory, then press Enter.")
    : (fr ? "Cliquez dans le champ (ou appuyez sur Entrée) : la réponse disparaîtra pour tester votre mémoire."
      : "Click the input box (or press Enter): the answer will hide so you can type from memory.");
  const fb = $("ex-feedback-box");
  fb.style.display = "block";
  fb.className = "feedback-box warn";
  fb.innerHTML = `<div id="part-build-heading" class="feedback-title">${escapeHtml(heading)}</div>
    <div id="part-build-cue" class="sentence-repair" lang="fr"${pb.cueHidden ? " hidden" : ""}>${escapeHtml(stageText)}</div>
    <div id="part-build-status" class="lesson-note" role="status" style="${isError ? "color:#6f2a24;" : ""}">${escapeHtml(statusMsg || defaultStatus)}</div>`;
  $("btn-ex-check").textContent = isWhole
    ? (fr ? "Vérifier la phrase" : "Check sentence")
    : (fr ? "Vérifier la partie" : "Check part");
  const skip = $("btn-ex-reveal");
  skip.style.display = "inline-block";
  skip.textContent = fr ? "Passer la construction →" : "Skip build →";
}

function startPartBuildPractice(grade, repair, parts) {
  if (!pState.runner?.exercise || !Array.isArray(parts) || parts.length < 2) return;
  showPracticeActionError("");
  const target = repair ? `${repair.before || ""}${repair.target || ""}${repair.after || ""}`
    : (grade?.expected_primary || pState.runner.exercise.accepted?.[0] || "");
  if (!target) return;
  const moveOn = Boolean(pState.awaitingAdvance || pState.pendingPartBuild?.moveOn);
  pState.pendingPartBuild = null;
  pState.rewrite = null;
  pState.awaitingAdvance = false;
  pState.partBuild = {
    parts: parts.slice(),
    target,
    stageIdx: 0,
    moveOn,
    cueHidden: false,
  };
  const inp = activeInputEl();
  inp.readOnly = false;
  inp.value = "";
  inp.blur();
  syncPeekGuard("");
  renderPartBuildStage();
  $("btn-ex-check").focus();
}

function finishPartBuildPractice() {
  const pb = pState.partBuild;
  if (!pb) return;
  pState.partBuild = null;
  const inp = activeInputEl();
  const fr = uiLang === "fr";
  const fb = $("ex-feedback-box");
  fb.className = "feedback-box ok";
  fb.innerHTML = `<div class="feedback-title">${escapeHtml(fr ? "Phrase construite de mémoire !" : "Built from memory!")}</div>
    <div id="part-build-status" class="lesson-note" role="status" style="color:#234b38;">${escapeHtml(
      pb.moveOn
        ? (fr ? "Continuez lorsque vous êtes prêt." : "Continue when you are ready.")
        : (fr ? "Cliquez sur Réessayer pour vérifier votre réponse." : "Press Try again to check your answer.")
    )}</div>`;
  if (pb.moveOn) {
    pState.awaitingAdvance = true;
    inp.readOnly = true;
    $("btn-ex-check").textContent = uiT("continue", "Continue");
    $("btn-ex-reveal").style.display = "none";
    $("btn-ex-reveal").textContent = uiT("move_on_arrow", "Move on →");
    $("btn-ex-check").focus();
  } else {
    pState.awaitingAdvance = false;
    inp.readOnly = false;
    $("btn-ex-check").textContent = uiT("try_again", "Try again");
    $("btn-ex-reveal").textContent = uiT("move_on_arrow", "Move on →");
    focusPracticeInput();
  }
}

function checkPartBuildPractice() {
  const pb = pState.partBuild;
  if (!pb) return;
  const inp = activeInputEl();
  const fr = uiLang === "fr";
  const value = normalizeRewriteAnswer(inp.value);
  if (!value) {
    inp.focus();
    hidePartBuildCue();
    return;
  }
  const isWhole = pb.stageIdx >= pb.parts.length;
  const matched = value === normalizeRewriteAnswer(isWhole ? pb.target : pb.parts[pb.stageIdx]);
  recordCorrection(isWhole ? "whole" : "part", matched, isWhole ? undefined : pb.stageIdx + 1);
  if (matched) {
    if (isWhole) {
      finishPartBuildPractice();
      return;
    }
    const completedNum = pb.stageIdx + 1;
    pb.stageIdx += 1;
    pb.cueHidden = false;
    inp.value = "";
    inp.blur();
    const nextMsg = pb.stageIdx >= pb.parts.length
      ? (fr
        ? "Toutes les parties réussies ✓ — Observez maintenant la phrase complète, puis cliquez dans le champ pour l’écrire de mémoire."
        : "All parts ✓ — Now study the whole sentence, then click the box to write it from memory.")
      : (fr
        ? `Partie ${completedNum} réussie ✓ — Observez la partie ${pb.stageIdx + 1}, puis cliquez dans le champ pour l’écrire de mémoire.`
        : `Part ${completedNum} ✓ — Study part ${pb.stageIdx + 1}, then click the box to type from memory.`);
    renderPartBuildStage(nextMsg, false);
    $("btn-ex-check").focus();
    return;
  }
  pb.cueHidden = false;
  inp.value = "";
  inp.blur();
  renderPartBuildStage(
    fr
      ? "Pas encore — observez de nouveau la réponse ci-dessus, puis cliquez dans le champ pour réessayer de mémoire."
      : "Not quite — study the answer above again, then click the box to try from memory.",
    true,
  );
  $("btn-ex-check").focus();
}

[$("ex-text-input"), $("ex-textarea-input")].forEach((el) => {
  el?.addEventListener("focus", hidePartBuildCue);
  el?.addEventListener("pointerdown", hidePartBuildCue);
});

async function submitCheck(selfCheckPassed = null) {
  if (!pState.runner) return;
  // Local rehearsal can start while the reveal is being saved. Graded
  // submissions and advancement still wait for the server.
  const localRepair = pState.partBuild || pState.pendingPartBuild || pState.pendingRewrite || pState.rewrite;
  if (pState.inFlight && !(pState.savingReveal && localRepair)) return;
  showPracticeActionError("");
  if (pState.pendingRewrite) {
    startRewritePractice(pState.lastGrade, pState.repair);
    return;
  }
  if (pState.partBuild) {
    checkPartBuildPractice();
    return;
  }
  if (pState.pendingPartBuild && selfCheckPassed === null) {
    const pending = pState.pendingPartBuild;
    startPartBuildPractice(pending.grade, pending.repair, pending.parts);
    return;
  }
  if (pState.rewrite) {
    checkRewritePractice();
    return;
  }
  if (pState.spellingRepeatPending) {
    $("spelling-repeat-input")?.focus();
    return;
  }
  if (pState.awaitingAdvance && selfCheckPassed === null) {
    const set = pState.runner.set;
    const slot = set.slots[set.current_idx];
    await advancePractice(Boolean(slot.retry_arm && !slot.completed));
    return;
  }
  const inp = activeInputEl();
  const val = inp.value;
  if (selfCheckPassed !== null && val !== pState.lastCheckedInput) selfCheckPassed = null;
  if (val.trim() === "" && selfCheckPassed === null) {
    const fb = $("ex-feedback-box");
    fb.style.display = "block";
    fb.className = "feedback-box warn";
    fb.innerHTML = `<div class="feedback-title">${escapeHtml(uiT("type_french_first", "Type your French answer first."))}</div>`;
    focusPracticeInput();
    return;
  }
  pState.lastCheckedInput = val;
  setPeekHidden(false);
  pState.inFlight = true;
  const reqId = `req_${Date.now()}_${++pState.reqCounter}`;
  const slotIdx = pState.runner.set.current_idx;
  const clock = attemptClock;
  tickAttempt();
  const timed = clock && !clock.checked && !clock.interruptions && !clock.remedial;
  if (clock) {
    clock.waiting = true;
    clock.last = null;
  }
  // Freeze the submitted draft while the server checks it. This prevents
  // a late response from confirming or overwriting a different wording.
  const wasReadOnly = inp.readOnly;
  let rendered = false;
  inp.readOnly = true;
  try {
    const res = await apiFetch("/api/practice/check", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        response_text: val,
        repair_policy: 1,
        lab: practiceLab,
        presentation_id: pState.runner.presentation_id,
        first_check_ms: timed ? clock.active : undefined,
        first_hint_ms: timed ? clock.hint : undefined,
        prompt_played: Boolean(clock?.played),
        used_hint: pState.usedHint,
        self_check_passed: selfCheckPassed,
        request_id: reqId,
        set_id: pState.runner.set.set_id,
        slot_index: slotIdx,
        assistance: pState.assistance,
      }),
    });
    if (!res.ok) {
      showPracticeActionError(res.status === 409
        ? (uiLang === "fr" ? "L'exercice a changé. Rechargez la page ou continuez depuis l'accueil."
          : "The exercise changed. Reload the page or continue from Home.")
        : (uiLang === "fr" ? `La vérification a échoué (HTTP ${res.status}). Réessayez.`
          : `Check failed (HTTP ${res.status}). Please try again.`));
      return;
    }
    const data = await res.json();
    if (data.stale_ignored) return;
    if (data.set) pState.runner.set = data.set;
    const checkedSlot = pState.runner.set.slots[slotIdx];
    updateRunnerProgress(pState.runner.set);
    pState.repair = data.repair || null;
    pState.explanation = data.explanation || null;
    pState.explanationFr = data.explanation_fr || null;
    if (hasListeningHint(pState.runner)) {
      closeRunnerContext();
      if (data.grade.passed) $("btn-runner-context").hidden = false;
      $("btn-runner-context").textContent = data.grade.passed ? uiT("review_btn", "Review") : uiT("hint", "Hint");
    }
    if (data.grade?.needs_self_check && data.update?.attempt_consumed === false &&
        inp.value !== val) {
      // Preview-only criteria belong to the old wording; consumed
      // uncertain-wording attempts must still be rendered and snapshotted.
      pState.awaitingSelfCheck = false;
      pState.lastGrade = null;
      inp.readOnly = false;
      rendered = true;
      const fb = $("ex-feedback-box");
      fb.style.display = "block";
      fb.className = "feedback-box warn";
      fb.innerHTML = `<div class="feedback-body">${escapeHtml(uiLang === "fr"
        ? "Votre réponse a changé pendant la vérification. Vérifiez la nouvelle formulation."
        : "Your answer changed while it was being checked. Check the new wording.")}</div>`;
      syncPeekGuard(inp.value);
      return;
    }
    scheduleSpelling(pState.runner, data.grade, pState.repair, val);
    if (clock && clock === attemptClock && data.update?.attempt_consumed !== false && !data.duplicate_ignored) {
      if (clock.checked) observeRepair("retry");
      clock.checkedAt ??= clock.active;
      clock.checkEdits ??= clock.edits;
      clock.checked = true;
      clock.reading = true;
      if (checkedSlot.retry_arm === "reveal_first") observeRepair("reveal");
      snapshotAttempt("checked");
    }
    await renderFeedback(data.grade, data.update);
    rendered = true;
    if (clock && clock === attemptClock && clock.labShown && data.grade.needs_self_check)
      snapshotAttempt(clock.checked ? "checked" : "open");
  } catch (err) {
    if (err?.message !== "unauthorized") {
      showPracticeActionError(uiLang === "fr"
        ? "Connexion interrompue. Vérifiez votre connexion puis réessayez."
        : "Connection interrupted. Check your connection and try again.");
    }
  } finally {
    if (!rendered && inp === activeInputEl()) inp.readOnly = wasReadOnly;
    if (clock && clock === attemptClock) {
      clock.waiting = false;
      resumeAttempt();
    }
    if (pState.runner && !$("ex-feedback-box").getClientRects().length) syncPeekGuard(inp.value);
    pState.inFlight = false;
  }
}

function answerSentenceForVoice(ex) {
  const answer = ex?.model_answer || ex?.accepted?.[0] || "";
  if (!answer) return "";
  if (ex.sentence_before != null || ex.sentence_after != null) {
    return `${ex.sentence_before || ""}${answer}${ex.sentence_after || ""}`.trim();
  }
  return answer;
}

function appendAnswerAudioControl(container) {
  const ex = pState.runner?.exercise;
  const ansAudio = ex?.answer_audio;
  if (!ansAudio) {
    const spoken = answerSentenceForVoice(ex);
    const synth = window.speechSynthesis;
    const Utterance = window.SpeechSynthesisUtterance;
    if (!spoken || !synth || !Utterance) return;
    const row = document.createElement("div");
    row.className = "audio-row";
    row.style.marginTop = "0.45rem";
    const btn = document.createElement("button");
    btn.type = "button";
    btn.id = "btn-answer-listen";
    btn.className = "audio-btn";
    btn.textContent = uiT("listen_device_voice", "Listen (device voice)");
    btn.addEventListener("click", () => {
      synth.cancel();
      const utterance = new Utterance(spoken);
      utterance.lang = "fr-CA";
      utterance.rate = 0.9;
      const voices = synth.getVoices?.() || [];
      const voice = voices.find((v) => v.lang?.toLowerCase() === "fr-ca")
        || voices.find((v) => v.lang?.toLowerCase().startsWith("fr"));
      if (voice) utterance.voice = voice;
      // Device speech is an unversioned exposure, not a clip receipt.
      const runner = pState.runner;
      utterance.onstart = () => {
        if (runner !== pState.runner) return;
        recordAudioExposureOnly(runner, runner.presentation_id);
      };
      synth.speak(utterance);
    });
    const sp = document.createElement("span");
    sp.className = "audio-tag";
    sp.dataset.i18n = "audio_device_tts";
    sp.textContent = uiT("audio_device_tts");
    row.appendChild(btn);
    row.appendChild(sp);
    container.appendChild(row);
    return;
  }
  const row = document.createElement("div");
  row.className = "audio-row";
  row.style.marginTop = "0.45rem";
  const btn = document.createElement("button");
  btn.type = "button";
  btn.id = "btn-answer-listen";
  btn.className = "audio-btn";
  btn.textContent = uiT("replay_audio", "Replay (Esc)");
  btn.addEventListener("click", () => {
    playPracticeAudio(ansAudio, btn, { toggleIfPlaying:true, role:"answer" });
    focusPracticeInput();
  });
  const sp = document.createElement("span");
  setAudioOriginTag(sp, ansAudio, true);
  row.appendChild(btn);
  row.appendChild(sp);
  container.appendChild(row);
}

// Only isolate a close spelling mismatch. Never fill in the rest of the
// answer from the key: the normal grader checks the learner's whole draft.
function spellingFocus(draft, expected) {
  const words = text => Array.from(text.matchAll(/\p{L}[\p{L}\p{M}]*/gu));
  const typed = words(draft), key = words(expected);
  if (typed.length !== key.length) return null;
  const lower = word => word.normalize("NFC").toLowerCase();
  const changed = typed.filter(([word], i) => lower(word) !== lower(key[i][0]));
  if (changed.length !== 1) return null;
  const match = changed[0], wrong = lower(match[0]), right = lower(key[typed.indexOf(match)][0]);
  if (right.length < 5) return null;
  let left = 0, tail = 0;
  while (left < wrong.length && wrong[left] === right[left]) left++;
  while (left + tail < Math.min(wrong.length, right.length) &&
         wrong.at(-1-tail) === right.at(-1-tail)) tail++;
  if (Math.max(wrong.length, right.length) - left - tail > 2) return null;
  const end = right.length - tail;
  const highlighted = end === left ? `<mark>${right}</mark>` :
    `${right.slice(0,left)}<mark>${right.slice(left,end)}</mark>${right.slice(end)}`;
  return { highlighted, word:right, cursor:match.index,
    draft:draft.slice(0,match.index) + draft.slice(match.index + match[0].length) };
}

// A device-local recall warm-up, separate from graded sets. Keep only
// source examples, never learner drafts or a generated answer key.
const spellingKey = "practice:spelling:v1";
const dayMs = 86400000;
function spellingQueue() {
  try {
    return JSON.parse(localStorage.getItem(spellingKey) || "[]")
      .filter(x => x?.word && x.examples?.length && Number.isFinite(x.due))
      .sort((a,b) => a.due - b.due);
  } catch { return []; }
}

function saveSpelling(items) {
  try { localStorage.setItem(spellingKey, JSON.stringify(items.slice(-60))); }
  catch { /* Storage may be disabled; practice still works. */ }
}

function otherSpellingExample(readings, episode, word, original) {
  const words = text => text.normalize("NFC").toLowerCase().match(/\p{L}+/gu) || [];
  const exclude = words(original).join(" ");
  for (const reading of readings) {
    if (reading.section_kind !== "dialogue" || reading.episode !== episode) continue;
    for (const line of reading.body_fr.split("\n")) {
      const sentence = line.replace(/^[–—-]\s*/, "").trim().normalize("NFC");
      if (sentence.length > 140 || !/[.!?]$/.test(sentence)) continue;
      const tokens = words(sentence);
      if (tokens.includes(word) && tokens.length >= 4 && tokens.join(" ") !== exclude)
        return {sentence, source:reading.source_ref};
    }
  }
}

function spellingModel(grade, repair) {
  return repair?.full_attempt ? repair.before + repair.target + repair.after : grade.expected_primary;
}

async function scheduleSpelling(runner, grade, repair, draft) {
  if (grade.needs_self_check || grade.is_open_task || grade.self_assessed_only ||
      !grade.expected_primary || pState.assistance.used_choice_selection) return;
  const sentence = (repair ? repair.before + repair.target + repair.after : grade.expected_primary).normalize("NFC");
  const words = sentence.toLowerCase().match(/\p{L}+/gu) || [];
  const queue = spellingQueue();
  const now = Date.now();
  // A recent exposure is not evidence of retention.
  for (const item of queue) {
    if (words.includes(item.word)) item.due = Math.max(item.due, now + dayMs);
  }
  const miss = !grade.passed && spellingFocus(draft, spellingModel(grade, repair));
  if (!miss) {
    if (queue.length) saveSpelling(queue);
    return;
  }
  const word = miss.word;
  if (practiceLab.spelling_loop) {
    pState.spellingRetry = word;
    const wordIndex = repeatWords(runner).indexOf(word);
    if (wordIndex >= 0) writeRepeatState(runner, wordIndex, "pending");
  }
  const examples = words.length >= 3 && sentence.length <= 180
    ? [{sentence, source:runner.exercise.source_note || runner.skill.title}] : [];
  const prior = queue.find(x => x.word === word);
  const entry = {word, due:now + dayMs, stage:0, examples:examples.length ? examples : prior?.examples || []};
  saveSpelling([...queue.filter(x => x.word !== word), entry]);
  if (!isSofadSkill(runner.skill)) return;
  const episode = runner.skill.episode;
  const readings = await fetchSofadReadings(episode).catch(() => []);
  const other = otherSpellingExample(readings, episode, word, sentence);
  if (!other) return;
  const fresh = spellingQueue();
  const current = fresh.find(x => x.word === word);
  if (current && current.due !== entry.due) return;
  entry.examples = [other, ...examples];
  saveSpelling([...fresh.filter(x => x.word !== word), entry]);
  if (runner === pState.runner && pState.awaitingAdvance && pState.spellingRetry === word)
    showSpellingTransfer(word);
}

function showSpellingTransfer(word) {
  const box = $("spelling-transfer");
  const entry = spellingQueue().find(x => x.word === word);
  if (!box || !entry || entry.examples.length < 2) return;
  const {sentence, source} = entry.examples[0];
  box.innerHTML = `<p lang="fr">${escapeHtml(sentence)}</p>
    <div class="lesson-note">${escapeHtml(source)}</div>
    Say a different sentence with <strong lang="fr">${escapeHtml(word)}</strong>.`;
}

const repeatKey = "practice:lab:repeat";
function repeatSlotKey(runner) {
  return `${runner.set.set_id}:${runner.set.slots[runner.set.current_idx].slot_id}:${runner.exercise.id}`;
}
function repeatWords(runner) {
  const ex = runner.exercise;
  // Keep the accepted answer first so saved blank indices remain valid.
  return [ex.accepted?.[0], ex.sentence_before, ex.sentence_after].join(" ")
    .normalize("NFC").toLowerCase().match(/\p{L}+/gu) || [];
}
function readRepeatState() {
  try { return JSON.parse(sessionStorage.getItem(repeatKey)) || null; } catch (_) { return null; }
}
function writeRepeatState(runner, index, phase) {
  try {
    sessionStorage.setItem(repeatKey, JSON.stringify({
      slot:repeatSlotKey(runner), index, phase,
    }));
  } catch (_) {}
}
function clearRepeatState() {
  try { sessionStorage.removeItem(repeatKey); } catch (_) {}
}
function restoreSpellingRepeat(runner) {
  // Remember only a position in the existing model, never the draft or word.
  const pending = readRepeatState();
  if (pending?.slot !== repeatSlotKey(runner) || !Number.isInteger(pending.index)) return false;
  const word = repeatWords(runner)[pending.index];
  if (!word) return false;
  const fb = $("ex-feedback-box");
  fb.className = "feedback-box ok";
  fb.style.display = "block";
  fb.innerHTML = `<div id="fb-audio-slot"></div><div id="spelling-repeat-slot"></div>`;
  appendAnswerAudioControl($("fb-audio-slot"));
  mountSpellingRepeat(word, $("spelling-repeat-slot"));
  return true;
}
function mountSpellingRepeat(word, slot) {
  const entry = spellingQueue().find((x) => x.word === word);
  const example = entry?.examples?.[0]?.sentence || "";
  const normalizedWord = word.normalize("NFC").toLowerCase();
  const masked = example ? example.replace(/\p{L}+/gu, (token) =>
    token.normalize("NFC").toLowerCase() === normalizedWord ? "____" : token) : "";
  const fr = uiLang === "fr";
  slot.innerHTML = `<div id="spelling-repeat" class="source-drawer" aria-live="polite">
    <strong>${fr ? "Épelez encore de mémoire" : "Spell it once more from memory"}</strong>
    ${masked ? `<p lang="fr">${escapeHtml(masked)}</p>` : ""}
    <div style="display:flex;gap:0.45rem;align-items:center;">
      <input id="spelling-repeat-input" class="practice-input" lang="fr" aria-label="${fr ? "Épeler le mot de mémoire" : "Spell the word from memory"}" autocomplete="off" autocapitalize="none" spellcheck="false">
      <button type="button" id="spelling-repeat-check" class="btn">${fr ? "Vérifier" : "Check"}</button>
    </div>
    <div id="spelling-repeat-status" class="lesson-note" role="status"></div>
    <button type="button" id="spelling-repeat-skip" class="btn link">${fr ? "Passer cette répétition" : "Skip this repeat"}</button>
  </div>`;
  const input = $("spelling-repeat-input"), status = $("spelling-repeat-status");
  const next = $("btn-ex-check"), defer = $("btn-ex-defer-advance");
  pState.spellingRepeatPending = word;
  const runner = pState.runner;
  writeRepeatState(runner, repeatWords(runner).indexOf(normalizedWord), "repeat");
  $("runner-exercise-stage").classList.add("spelling-pending");
  labShown("spelling_loop");
  next.disabled = true;
  defer.disabled = true;
  const complete = (spelled) => {
    if (runner !== pState.runner || !pState.spellingRepeatPending) return;
    if (spelled && attemptClock) attemptClock.labSpelled = true;
    pState.spellingRepeatPending = null;
    pState.spellingRetry = null;
    clearRepeatState();
    $("runner-exercise-stage").classList.remove("spelling-pending");
    next.disabled = false;
    defer.disabled = false;
    input.hidden = $("spelling-repeat-check").hidden = $("spelling-repeat-skip").hidden = true;
    slot.hidden = !spelled;
    if (spelled) status.textContent = fr ? "Épelé de mémoire." : "Spelled from memory.";
    // Showing the completed correction again is exposure, not a new grade.
    if (runner.set.slots[runner.set.current_idx].completed)
      runner.repeatExposure = persistAssist({revealed_solution:true}, undefined, "solution");
    next.focus();
  };
  const check = () => {
    const attempt = input.value.trim().normalize("NFC").toLowerCase();
    if (!attempt) return input.focus();
    recordCorrection("spelling", attempt === normalizedWord);
    if (attempt === normalizedWord) return complete(true);
    status.textContent = fr ? "Pas tout à fait. Réessayez de mémoire." : "Not quite. Try again from memory.";
    input.value = "";
    input.focus();
  };
  $("spelling-repeat-check").onclick = check;
  input.onkeydown = (ev) => {
    if (ev.key === "Enter" && !ev.isComposing) { ev.preventDefault(); check(); }
  };
  $("spelling-repeat-skip").onclick = () => complete(false);
  input.focus();
}

function dueSpelling() {
  return spellingQueue().find(x => x.due <= Date.now());
}

function reviewSpelling(item, resume) {
  const dialog = $("spelling-review"), form = dialog.querySelector("form");
  if (dialog.open) return;
  const input = form.querySelector("input"), check = form.querySelector(".primary"), skip = form.querySelector(".link");
  const example = item.examples[item.stage % item.examples.length];
  const text = $("spelling-sentence"), result = $("spelling-result");
  text.textContent = example.sentence.replace(/\p{L}+/gu, w => w.toLowerCase() === item.word ? "____" : w);
  result.textContent = item.stage === 0 ? `${item.word.length} letters · starts with ${item.word[0]}`
    : item.stage === 1 ? `${item.word.length} letters` : "";
  input.value = "";
  input.hidden = skip.hidden = false;
  check.textContent = "Check";
  let checked = false;
  const finish = () => {
    endDecision(checked);
    dialog.close();
    resume();
  };
  skip.onclick = finish;
  form.onsubmit = e => {
    e.preventDefault();
    if (checked) return finish();
    const attempt = input.value.trim().normalize("NFC").toLowerCase();
    if (!attempt) return input.focus();
    checked = true;
    const matches = attempt === item.word;
    const queue = spellingQueue();
    const current = queue.find(x => x.word === item.word && x.due === item.due);
    if (current) {
      current.stage = matches ? item.stage + 1 : 0;
      if (current.stage < 3) current.due = Date.now() + [1,3,7][current.stage] * dayMs;
      saveSpelling(queue.filter(x => x.stage < 3));
    }
    input.hidden = skip.hidden = true;
    text.textContent = example.sentence;
    result.textContent = (matches ? "From memory. " : `The source uses « ${item.word} ». `) + example.source;
    check.textContent = "Continue";
    check.focus();
  };
  dialog.showModal();
  startedDecision();
  dialog.oncancel = () => endDecision(checked);
  input.focus();
}

function maybeAutoPlayAnswerAudio() {
  const ex = pState.runner?.exercise;
  const answerAudio = ex?.answer_audio;
  if (!pState.autoPlayCorrect || !answerAudio) return;
  playPracticeAudio(answerAudio, $("btn-answer-listen"), { auto:true, role:"answer" });
}

function isOwnSentenceEligible(ex) {
  return Boolean(ex && ownSentenceTarget().skill);
}

function ownSentenceTarget() {
  if (pState.runner?.skill?.id) return { skill: pState.runner.skill, exercise: pState.runner.exercise || null };
  if (completedSkill?.id) return { skill: completedSkill, exercise: null };
  const homeSkill = pState.home?.skills?.find((s) => s.id === pState.home?.current_skill_id) || pState.home?.skills?.[0];
  return { skill: homeSkill || null, exercise: null };
}

function openOwnSentenceDialog() {
  const { skill, exercise } = ownSentenceTarget();
  const dialog = $("own-sentence-dialog");
  if (!dialog || !skill) return;
  dialog.dataset.skillId = skill.id;
  dialog.dataset.exerciseId = exercise?.id || "";
  $("own-sentence-title").textContent = uiT("own_sentence_title", "Write your own sentence");
  $("own-sentence-close").textContent = uiT("close", "Close");
  $("own-sentence-rule").textContent = `${skill.title} — ${skill.one_sentence_rule}`;
  $("own-sentence-input").placeholder = uiT("own_sentence_placeholder", "Write your own sentence in French…");
  $("own-sentence-check").textContent = uiT("check_with_ai", "Check with AI");
  $("own-sentence-status").textContent = uiT("ai_self_check_note", "AI draft · self-check, not an official answer key.");
  const feedback = $("own-sentence-feedback");
  feedback.style.display = "none";
  feedback.innerHTML = "";
  if (!dialog.open) dialog.showModal();
  const inp = $("own-sentence-input");
  if (!inp.value.trim() && exercise) inp.value = activeInputEl()?.value || "";
  setTimeout(() => inp.focus(), 20);
}

async function checkOwnSentence() {
  const dialog = $("own-sentence-dialog");
  const input = $("own-sentence-input");
  const status = $("own-sentence-status");
  const feedback = $("own-sentence-feedback");
  const text = input.value.trim();
  if (!text) return input.focus();
  const btn = $("own-sentence-check");
  if (btn.disabled) return;
  btn.disabled = true;
  status.textContent = uiT("checking_ai", "Checking…");
  feedback.style.display = "none";
  try {
    const res = await apiFetch("/api/practice/own-sentence", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        skill_id: dialog.dataset.skillId || null,
        exercise_id: dialog.dataset.exerciseId || null,
        response_text: text,
        lang: uiLang,
      }),
    });
    const data = res.ok ? await res.json() : null;
    feedback.style.display = "block";
    if (!data?.available) {
      feedback.className = "feedback-box warn";
      feedback.innerHTML = `<div class="feedback-title">${escapeHtml(uiT("ai_unavailable_title", "AI check unavailable"))}</div>
        <div class="feedback-body">${escapeHtml(data?.feedback || uiT("ai_unavailable_body", "Compare with the rule or send Feedback."))}</div>`;
      status.textContent = uiT("ai_self_check_note", "AI draft · self-check, not an official answer key.");
      return;
    }
    feedback.className = `feedback-box ${data.ok ? "ok" : "warn"}`;
    const corrected = data.corrected_fr
      ? `<div class="feedback-body"><strong>${escapeHtml(uiT("suggested_version", "Suggested version"))} :</strong> <span lang="fr">${escapeHtml(data.corrected_fr)}</span></div>`
      : "";
    feedback.innerHTML = `<div class="feedback-title">${escapeHtml(data.ok ? uiT("own_sentence_ok", "Your sentence works") : uiT("own_sentence_fix", "One more thing to fix"))}</div>
      <div class="feedback-body" lang="${uiLang === "fr" ? "fr" : "en"}">${escapeHtml(data.feedback || "")}</div>
      ${corrected}
      <div class="lesson-note">${escapeHtml(uiT("ai_self_check_note", "AI draft · self-check, not an official answer key."))}</div>`;
    status.textContent = uiT("ai_checked", "Checked");
  } catch (_) {
    feedback.style.display = "block";
    feedback.className = "feedback-box warn";
    feedback.innerHTML = `<div class="feedback-title">${escapeHtml(uiT("ai_unavailable_title", "AI check unavailable"))}</div>
      <div class="feedback-body">${escapeHtml(uiT("ai_unavailable_body", "Compare with the rule or send Feedback."))}</div>`;
    status.textContent = "";
  } finally {
    btn.disabled = false;
  }
}

$("own-sentence-close").onclick = () => $("own-sentence-dialog").close();
$("own-sentence-check").onclick = checkOwnSentence;
$("own-sentence-input").onkeydown = (ev) => {
  if (ev.key === "Enter" && !ev.shiftKey && !ev.isComposing) {
    ev.preventDefault();
    checkOwnSentence();
  }
};
document.addEventListener("click", (ev) => {
  if (ev.target.closest("[data-own-sentence]")) openOwnSentenceDialog();
  if (ev.target.closest("[data-rewrite-answer]")) startRewritePractice(pState.lastGrade, pState.repair);
  if (ev.target.closest("[data-build-parts]")) {
    const parts = pState.repair?.parts;
    if (Array.isArray(parts) && parts.length > 1) startPartBuildPractice(pState.lastGrade, pState.repair, parts);
  }
});

async function renderFeedback(grade, update) {
  pState.lastGrade = grade;
  pState.lastUpdate = update;
  pState.pendingRewrite = false;
  pState.rewrite = null;
  pState.lastRewrite = null;
  pState.partBuild = null;
  pState.pendingPartBuild = null;
  setPeekHidden(false);
  const fb = $("ex-feedback-box");
  fb.style.display = "block";
  const set = pState.runner?.set;
  const slot = set?.slots?.[set.current_idx];

  if (grade.verdict === "empty") {
    fb.className = "feedback-box warn";
    fb.innerHTML = `<div class="feedback-title">${escapeHtml(localizeGradeReason(grade.reason))}</div>`;
    activeInputEl().readOnly = false;
    focusPracticeInput();
    return;
  }

  if (grade.needs_self_check) {
    pState.awaitingSelfCheck = true;
    activeInputEl().readOnly = false;
    fb.className = "feedback-box warn";
    const isUncertain = grade.verdict === "uncertain_wording";
    const critHtml = (grade.open_criteria_results || []).map((c) =>
      `<div>${c.met ? "✓" : "•"} ${escapeHtml(c.label)}</div>`
    ).join("");
    const origBadge = grade.model_answer_origin ? `<span class="origin-badge ${grade.model_answer_origin}">${originLabel(grade.model_answer_origin)}</span>` : "";
    const draftNote = slot?.initial_draft
      ? `<div style="font-size:0.82rem;color:var(--muted);margin-bottom:0.4rem;"><strong>${uiT("initial_draft", "Your initial draft")}:</strong> ${escapeHtml(slot.initial_draft)}</div>`
      : "";
    const fr = uiLang === "fr";
    const model = grade.model_answer || grade.expected_primary || "";
    const longVariant = isUncertain && model.trim().split(/\s+/).length >= 6;
    const selfCompare = practiceLab.self_check_diff || longVariant
      ? selfCheckCompareHtml(pState.lastCheckedInput, model) : "";
    if (selfCompare && practiceLab.self_check_diff) labShown("self_check_diff");
    const title = isUncertain
      ? (fr ? "Votre formulation diffère des réponses enregistrées — comparez les différences puis confirmez ou reformulez (aucun faux échec enregistré) :"
            : "Your wording differs from the stored keys — compare the differences, then confirm or rephrase (no false failure logged):")
      : (fr ? "Vérifiez votre réponse à partir de ces critères (validation par auto-évaluation) :"
            : "Check your response against these criteria (completes by self-assessment):");
    fb.innerHTML = `<div style="font-weight:700;margin-bottom:0.35rem;">${escapeHtml(title)}</div>
      ${selfCompare && slot?.initial_draft === pState.lastCheckedInput ? "" : draftNote}
      ${critHtml ? `<div style="font-size:0.88rem;margin-bottom:0.55rem;">${critHtml}</div>` : ""}
      <div id="model-answer-card" style="background:#fffdf7;border:1px solid #d8cdb8;border-radius:8px;padding:0.6rem 0.75rem;margin-bottom:0.65rem;">
        ${selfCompare ? `${selfCompare}${origBadge}` : `<div style="display:flex;gap:0.45rem;align-items:center;margin-bottom:0.25rem;">
          <strong style="font-size:0.84rem;">${fr ? "Réponse modèle" : "Model answer"}</strong> ${origBadge}
        </div>
        <div style="font-size:0.95rem;">${escapeHtml(grade.model_answer || "")}</div>`}
      </div>
      ${pState.explanation ? `<div id="ex-why-row" class="lesson-note" style="margin-bottom:0.5rem;color:var(--text);"><strong>${escapeHtml(uiT("why", "Why"))}:</strong> ${escapeHtml(localizeExplanation(pState.explanation, pState.explanationFr))}</div>` : ""}
      <div style="display:flex;flex-wrap:wrap;gap:0.5rem;">
        <button type="button" class="btn" id="btn-self-ok">${isUncertain ? (fr ? "Ma formulation convient — continuer" : "My wording fits — Continue") : (fr ? "Valider par auto-évaluation" : "Complete by self-assessment")}</button>
        ${grade.model_answer ? `<button type="button" class="btn primary" id="btn-self-memory">${fr ? "Masquer et réécrire de mémoire" : "Hide and rewrite from memory"}</button>` : ""}
        <button type="button" class="btn" id="btn-self-retry">${fr ? "Réviser et réessayer" : "Revise & try again"}</button>
      </div>`;
    appendAnswerAudioControl($("model-answer-card"));
    $("btn-self-ok").addEventListener("click", () => submitCheck(true));
    const revise = (clear) => {
      pState.awaitingSelfCheck = false;
      fb.style.display = "none";
      if (clear) activeInputEl().value = "";
      syncPeekGuard(activeInputEl().value);
      if (grade.model_answer || selfCompare) persistAssist({ revealed_solution: true }, activeInputEl().value, "solution");
      focusPracticeInput();
    };
    $("btn-self-retry").onclick = () => revise(false);
    if ($("btn-self-memory")) $("btn-self-memory").onclick = () => revise(true);
    return;
  }

  if (grade.passed) {
    pState.awaitingAdvance = true;
    activeInputEl().readOnly = true;
    pState.awaitingSelfCheck = false;
    fb.className = grade.accent_only_issue ? "feedback-box warn" : "feedback-box ok";
    const regNote = grade.register_note ? `<div class="lesson-note">${escapeHtml(grade.register_note)}</div>` : "";
    const selfNote = grade.self_assessed_only ? `<div class="lesson-note">${escapeHtml(uiT("self_assessment_note", "Logged as self-assessment (independent mastery requires unaided typed sentences)."))}</div>` : "";
    const explanationHtml = pState.explanation
      ? `<div id="ex-why-row" class="lesson-note" style="color:var(--text);"><strong>${escapeHtml(uiT("why", "Why"))}:</strong> ${escapeHtml(localizeExplanation(pState.explanation, pState.explanationFr))}</div>`
      : "";
    fb.innerHTML = `<div class="feedback-title">${escapeHtml(grade.accent_only_issue ? uiT("accepted_watch_accent", "Accepted (watch accent)") : uiT("correct_exclaim", "Correct!"))}</div>
      <div class="feedback-body" data-grade-reason="1">${escapeHtml(localizeGradeReason(grade.reason))}</div>
      ${regNote}
      ${selfNote}
      ${explanationHtml}
      <div id="fb-audio-slot"></div>
      <div class="lesson-note" style="font-weight:600;">${escapeHtml(uiT("press_enter_continue", "Press Enter to continue →"))}</div>`;
    appendAnswerAudioControl($("fb-audio-slot"));
    if (pState.spellingRetry && !grade.self_assessed_only) {
      const example = document.createElement("div");
      example.id = "spelling-transfer";
      $("fb-audio-slot").after(example);
      showSpellingTransfer(pState.spellingRetry);
      if (practiceLab.spelling_loop &&
          pState.lastCheckedInput.normalize("NFC").toLowerCase().match(/\p{L}+/gu)?.includes(pState.spellingRetry)) {
        const repeatSlot = document.createElement("div");
        repeatSlot.id = "spelling-repeat-slot";
        example.after(repeatSlot);
        mountSpellingRepeat(pState.spellingRetry, repeatSlot);
      }
    }
    maybeAutoPlayAnswerAudio();
    $("btn-ex-check").textContent = uiT("next", "Next");
    $("btn-ex-reveal").style.display = "none";
    $("btn-ex-defer-advance").style.display = (update?.can_early_advance || canEarlyAdvanceNow(set)) ? "inline-block" : "none";
    return;
  }

  // Repair-first error feedback: show targeted clue before revealing full diff/solution
  pState.awaitingAdvance = false;
  fb.className = "feedback-box warn";
  const showDiffNow = pState.diffRevealed || (slot?.attempts_on_slot || 0) > 1 ||
    slot?.retry_arm === "reveal_first" || (slot?.retry_arm && slot.assistance?.revealed_solution);
  const moveOn = slot?.retry_arm && showDiffNow;
  const needsRevealPersist = showDiffNow && !pState.assistance.revealed_solution;
  if (showDiffNow) {
    pState.diffRevealed = true;
  }
  if (moveOn) {
    activeInputEl().value = "";
    syncPeekGuard("");
  }
  const previousAnswer = moveOn && pState.lastCheckedInput
    ? `<div id="fb-previous-answer" class="lesson-note" style="color:var(--text);"><strong>${escapeHtml(uiLang === "fr" ? "Votre réponse initiale :" : "Your initial answer:")}</strong> « ${escapeHtml(pState.lastCheckedInput)} »</div>`
    : "";
  const repair = pState.repair;
  const parts = showDiffNow && Array.isArray(repair?.parts) && repair.parts.length > 1 ? repair.parts : [];
  const spelling = showDiffNow && !moveOn && grade.expected_primary && pState.lastCheckedInput
    ? spellingFocus(pState.lastCheckedInput, spellingModel(grade, repair)) : null;
  const repairSentence = repair
    ? `<div class="sentence-repair" lang="fr">${escapeHtml(repair.before)}<mark>${escapeHtml(repair.target)}</mark>${escapeHtml(repair.after)}</div>`
    : showDiffNow && grade.expected_primary
    ? `<div class="feedback-body"><strong>${escapeHtml(uiT("expected", "Expected"))}:</strong> « ${escapeHtml(grade.expected_primary)} »</div>`
    : "";
  const expectedHtml = showDiffNow && parts.length
    ? `<div class="lesson-note"><strong>${escapeHtml(uiT("answer_in_parts", "Build it in parts"))}</strong></div>
      <ol class="sentence-parts" lang="fr">${parts.map((part) => `<li>${escapeHtml(part)}</li>`).join("")}</ol>
      <button type="button" id="rehearse-parts" class="btn">${uiLang === "fr" ? "Répéter une partie à la fois" : "Rehearse one part at a time"}</button>
      <details class="sentence-whole"><summary>${escapeHtml(uiT("show_whole_sentence", "Show whole sentence"))}</summary>${repairSentence}</details>`
    : repairSentence;
  const ownBtn = isOwnSentenceEligible(pState.runner?.exercise)
    ? `<button type="button" class="btn link" data-own-sentence style="padding:0;font-size:0.82rem;">${escapeHtml(uiT("own_sentence_cta", "Try your own wording (AI check)"))}</button>` : "";
  const correctionText = repair ? `${repair.before || ""}${repair.target || ""}${repair.after || ""}` : (grade.expected_primary || "");
  const buildPartsBtn = !moveOn && practiceLab.auto_parts && parts.length > 1
    ? `<button type="button" class="btn" id="btn-build-parts" data-build-parts>${escapeHtml(uiLang === "fr" ? "Construire par parties de mémoire" : "Build in parts from memory")}</button>` : "";
  const rewriteBtn = !moveOn && showDiffNow && correctionText
    ? `<button type="button" class="btn" id="btn-rewrite-answer" data-rewrite-answer>${escapeHtml(uiLang === "fr" ? "Réécrire la correction" : "Rewrite the correction")}</button>` : "";
  const diffHtml = showDiffNow
    ? `${expectedHtml}${spelling
      ? `<div id="spelling-focus" class="sentence-repair" lang="fr">${spelling.highlighted}</div>`
      : parts.length ? ""
      : `<div class="diff-line">${(grade.diff || []).filter(s => s.kind !== "equal").map((s) => `<span class="diff-seg ${s.kind}">${escapeHtml(s.text)}</span>`).join("")}</div>`}
      <div id="fb-reveal-audio-slot"></div>
      <div class="feedback-actions">${!moveOn && (spelling || repair) ? `<button class="btn" id="retry-memory">${escapeHtml(spelling ? uiT("hide_spell_word", "Hide and spell just this word") : uiT("hide_try_memory", "Hide and try from memory"))}</button>` : ""}${buildPartsBtn}${rewriteBtn}${moveOn ? "" : ownBtn}</div>`
    : slot?.retry_arm ? "" : `<div class="feedback-actions"><button type="button" id="btn-fb-show-diff" class="btn link" style="padding:0;font-size:0.82rem;">${escapeHtml(uiT("show_diff_answer", "Show diff / answer"))}</button>${ownBtn}</div>`;
  const remMsg = (update?.remediation_inserted_count || 0) > 0
    ? `<div class="lesson-note" style="color:#6f2a24;">${escapeHtml(uiT("added_quick_reps", "Added quick retrieval reps on this pattern next, then this sentence comes back."))}</div>`
    : update?.requeued_exercise_id
    ? `<div class="lesson-note">${escapeHtml(uiT("pattern_will_return", "This pattern will come back shortly."))}</div>`
    : "";
  const explanationHtml = showDiffNow && pState.explanation
    ? `<div id="ex-why-row" class="lesson-note" style="color:var(--text);"><strong>${escapeHtml(uiT("why", "Why"))}:</strong> ${escapeHtml(localizeExplanation(pState.explanation, pState.explanationFr))}</div>`
    : "";
  const firstExample = pState.runner?.skill?.contrasting_examples?.[0]?.french || "";
  const ruleScaffold = practiceLab.rule_scaffold && showDiffNow && !slot?.retry_arm && pState.runner?.skill?.one_sentence_rule
    ? `<div id="rule-scaffold" class="lesson-note" style="color:var(--text);">
        <strong>${uiLang === "fr" ? "Règle" : "Rule"}:</strong> ${escapeHtml(pState.runner.skill.one_sentence_rule)}
        ${firstExample ? `<div lang="fr" style="margin-top:0.2rem;font-size:0.92rem;">${escapeHtml(firstExample)}</div>` : ""}
      </div>` : "";
  const autoRehearse = !moveOn && !spelling && practiceLab.auto_parts && parts.length &&
    activeInputEl().value === pState.lastCheckedInput;
  const repairClue = repair?.clue || "";
  const hiddenReferenceClue = /highlighted|model sentence|expected sentence|en surbrillance|phrase modèle|réponse attendue/i.test(repairClue);
  const clueText = moveOn ? (uiLang === "fr"
    ? "Dites la correction à voix haute ou dans votre tête, puis appuyez sur Entrée."
    : "Say the correction aloud or to yourself, then press Enter.")
    : spelling ? uiT("notice_spelling", "Notice the spelling, then type the word from memory.")
    : repair && showDiffNow && parts.length
      ? (uiLang === "fr" ? "Reconstruisez la phrase à partir des parties, puis tapez-la de mémoire." : "Rebuild the sentence from the parts, then type it from memory.")
    : repair && !showDiffNow && hiddenReferenceClue
      ? (uiLang === "fr" ? "Corrigez votre phrase de mémoire." : "Try correcting the sentence from memory.")
    : repair && showDiffNow && hiddenReferenceClue
      ? (uiLang === "fr" ? "Vérifiez la phrase modèle, puis tapez-la de mémoire." : "Check the model sentence, then type it from memory.")
    : repair ? repair.clue
    : slot?.retry_arm ? grade.repair_clue || (uiLang === "fr" ? "Essayez encore de mémoire." : "Try once more from memory.")
    : showDiffNow ? localizeGradeReason(grade.reason) : (grade.repair_clue || localizeGradeReason(grade.reason));
  const title = moveOn ? (uiLang === "fr" ? "Correction" : "Check the correction")
    : spelling ? uiT("one_word_practise", "One word to practise")
    : repair && showDiffNow ? uiT("check_full_sentence", "Check the full sentence")
    : uiT("try_one_correction", "Try one correction, then press Enter");
  fb.innerHTML = `<div class="feedback-title">${escapeHtml(title)}</div>
    <div class="feedback-body">${escapeHtml(clueText)}</div>
    ${previousAnswer}
    ${ruleScaffold}
    ${diffHtml}
    ${explanationHtml}
    ${remMsg}`;
  let rehearseStep = null;
  if (showDiffNow) {
    appendAnswerAudioControl($("fb-reveal-audio-slot"));
    maybeAutoPlayAnswerAudio();
    const rehearse = $("rehearse-parts");
    if (rehearse) {
      let index = 0;
      const retry = $("retry-memory");
      const audioSlot = $("fb-reveal-audio-slot");
      rehearseStep = (focusAction) => {
        const fr = uiLang === "fr";
        fb.innerHTML = `<div class="feedback-title">${fr ? "Dites les parties de mémoire, puis ajoutez celle-ci" : "Say the earlier parts from memory, then add this one"} · ${index + 1}/${parts.length}</div>
          <p lang="fr" id="part-cue" aria-live="polite"></p>
          ${ruleScaffold}`;
        $("part-cue").textContent = parts[index++];
        if (index < parts.length) {
          rehearse.textContent = uiT("next", "Next");
          fb.append(rehearse);
          if (focusAction) rehearse.focus();
        } else if (retry) {
          if (!spelling) retry.textContent = fr ? "Masquer et écrire la phrase" : "Hide and write the whole sentence";
          fb.append(retry);
          if (focusAction) retry.focus();
        } else if (focusAction) $("btn-ex-check").focus();
        fb.append(audioSlot);
      };
      rehearse.advance = (focusAction) => rehearseStep(focusAction);
      rehearse.onclick = () => {
        cancelPendingBuild();
        if (pState.rewrite) {
          pState.rewrite = null;
          $("btn-ex-check").textContent = uiT("try_again", "Try again");
        }
        rehearseStep(true);
      };
    }
    const ref = workbookRef(pState.runner);
    if (ref) {
      const check = document.createElement("button");
      check.className = "btn link";
      check.textContent = `${uiT("check_workbook", "Check workbook")} p. ${ref.page}${ref.activity}`;
      check.onclick = () => openWorkbook(ref.sa, ref, focusPracticeInput);
      fb.append(check);
    }
    if ($("retry-memory")) $("retry-memory").onclick = () => {
      const hideForRetry = () => {
        cancelPendingBuild();
        if (pState.rewrite) {
          pState.rewrite = null;
          $("btn-ex-check").textContent = uiT("try_again", "Try again");
        }
        if (attemptClock?.repair) {
          tickAttempt();
          attemptClock.hideMs ??= attemptClock.active - attemptClock.checkedAt;
          attemptClock.reading = false;
        }
        fb.style.display = "none";
        const input = activeInputEl();
        pState.spellingRetry = spelling?.word;
        input.value = spelling ? spelling.draft : "";
        if (spelling) {
          input.focus();
          input.setSelectionRange(spelling.cursor, spelling.cursor);
        }
        pState.diffRevealed = false;
        $("btn-ex-reveal").textContent = uiT("show_answer", "Show answer");
        syncPeekGuard(input.value);
        focusPracticeInput();
      };
      if (practiceLab.speak_gate) openSpeakGate(correctionText, hideForRetry);
      else hideForRetry();
    };
  }
  const showDiffBtn = $("btn-fb-show-diff");
  if (showDiffBtn) {
    showDiffBtn.addEventListener("click", async () => {
      if (pState.inFlight) return;
      pState.inFlight = true;
      try {
        observeRepair("reveal");
        pState.diffRevealed = true;
        await renderFeedback(grade, update);
      } finally {
        pState.inFlight = false;
      }
    });
  }
  const enterBuildsParts = parts.length > 1 && !autoRehearse && !spelling &&
    (moveOn || activeInputEl().value === pState.lastCheckedInput);
  pState.pendingPartBuild = enterBuildsParts ? { grade, repair, parts, moveOn } : null;
  pState.pendingRewrite = Boolean(moveOn && !enterBuildsParts && correctionText);
  pState.awaitingAdvance = Boolean(moveOn && !enterBuildsParts && !pState.pendingRewrite);
  activeInputEl().readOnly = Boolean(moveOn);
  $("btn-ex-check").textContent = enterBuildsParts
    ? (uiLang === "fr" ? "Construire par parties" : "Build in parts")
    : pState.pendingRewrite ? memoryRewriteLabel()
    : moveOn ? uiT("continue", "Continue") : uiT("try_again", "Try again");
  $("btn-ex-reveal").textContent = showDiffNow ? uiT("move_on_arrow", "Move on →") : uiT("show_answer", "Show answer");
  $("btn-ex-reveal").style.display = pState.awaitingAdvance ? "none" : "inline-block";
  if (moveOn) {
    $("btn-ex-hint").style.display = $("btn-ex-show-choices").style.display = $("ex-choices-row").style.display = "none";
    $("btn-ex-check").focus();
  } else if (autoRehearse && rehearseStep) {
    // Start the first part without moving keyboard focus from the answer
    // field; Enter advances parts while the focused draft is unchanged.
    if (ruleScaffold) labShown("rule_scaffold");
    rehearseStep(false);
    labShown("auto_parts");
  } else {
    if (ruleScaffold) labShown("rule_scaffold");
    focusPracticeInput();
  }
  if (needsRevealPersist) {
    pState.savingReveal = true;
    try {
      await persistAssist({ revealed_solution: true }, undefined, "solution");
    } finally {
      pState.savingReveal = false;
    }
  }
}

async function advancePractice(revealAndSkip = false, deferRemaining = false) {
  if (!pState.runner || pState.inFlight) return;
  if (pState.spellingRepeatPending) {
    $("spelling-repeat-input")?.focus();
    return;
  }
  showPracticeActionError("");
  const presentation = pState.runner.presentation_id;
  resetPracticeAudio();
  tickAttempt();
  if (attemptClock) {
    attemptClock.waiting = true;
    attemptClock.last = null;
  }
  pState.inFlight = true;
  try {
    if (pState.runner.repeatExposure) await pState.runner.repeatExposure;
    if (!await flushAudioExposures(presentation)) {
      showPracticeActionError(uiLang === "fr"
        ? "Impossible d'enregistrer l'écoute pour le moment. Vérifiez votre connexion, puis réessayez."
        : "Could not save the audio activity yet. Check your connection and try again.");
      return;
    }
    const res = await apiFetch("/api/practice/advance", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        dismiss_intro: false,
        set_id: pState.runner.set.set_id, presentation_id: pState.runner.presentation_id,
        slot_index: pState.runner.set.current_idx,
        reveal_and_skip: revealAndSkip,
        defer_remaining: deferRemaining,
      }),
    });
    if (!res.ok) {
      showPracticeActionError(res.status === 409
        ? (uiLang === "fr" ? "L'exercice a changé. Rechargez la page ou continuez depuis l'accueil."
          : "The exercise changed. Reload the page or continue from Home.")
        : (uiLang === "fr" ? `Impossible de passer à la suite (HTTP ${res.status}). Réessayez.`
          : `Could not move to the next item (HTTP ${res.status}). Please try again.`));
      return;
    }
    const data = await res.json();
    pState.rewrite = null;
    pState.pendingRewrite = false;
    pState.partBuild = null;
    pState.pendingPartBuild = null;
    finishAttempt(true);
    if (data.finished) {
      endDecision(!deferRemaining);
      if (pState.runner.set.mode === "delayed_review") finishWarmup();
      pState.awaitingAdvance = false;
      completedSkill = pState.home.skills.find(s => s.id === ownerId()) || pState.runner.skill;
      pState.runner = null;
      pState.home.active_runner = null;
      await loadPracticeHome();
      renderSummary(data.summary, data.next_skill_id, data.repair_focus);
    } else {
      pState.runner = data;
      pState.usedHint = false;
      pState.awaitingAdvance = false;
      pState.awaitingSelfCheck = false;
      pState.diffRevealed = false;
      renderRunner();
    }
  } catch (_) {
    showPracticeActionError(uiLang === "fr"
      ? "Connexion interrompue. Vérifiez votre connexion puis réessayez."
      : "Connection interrupted. Check your connection and try again.");
  } finally {
    if (attemptClock?.waiting) {
      attemptClock.waiting = false;
      resumeAttempt();
    }
    pState.inFlight = false;
  }
}

function renderSummary(sum, nextSkillId, focus) {
  pState.lastSummary = { sum, nextSkillId, focus };
  showSummaryCard();
  $("sum-options").open = false;
  const delayed = sum.mode === "delayed_review";
  $("sum-eyebrow").textContent = delayed
    ? uiT("delayed_review", "Delayed review")
    : uiT("session_complete", "Session complete");
  $("sum-title").textContent = delayed ? uiT("recall_warmup_complete", "Warm-up complete") : sum.verified_mastery
    ? uiT("ready_next_skill", "Ready for the next skill")
    : sum.advanced
    ? uiT("moved_forward", "Moved forward (independent mastery pending)")
    : uiT("review_rule_retry", "Review the rule, then try it from memory");
  $("sum-message").textContent = delayed
    ? (uiLang === "fr" ? "Les autres rappels restent dans la file."
      : "Remaining reviews stay queued for later.")
    : sum.summary_message || "";
  const repair = !delayed && !sum.should_advance && focus?.exercise_id;
  if (repair) {
    const cues = {
      listen_gap: ["Listen for the missing words", "listening blanks", "Listen once without reading. Type just the missing part, then replay to check."],
      dictation: ["Rebuild a sentence by ear", "dictations", "Listen for the whole idea, then write the sentence before you replay it."],
      sound_pair: ["Hear the difference between words", "sound pairs", "Say both words aloud, then type them in order."],
      independent_sentence: ["Build sentences without a model", "sentence prompts", "Say the sentence first. Write it without opening a hint."],
      guided_transform: ["Practise changing the sentence", "sentence changes", "Read the rule, then change one sentence without looking back."],
      recognition: ["Recognize the right form", "recognition prompts", "Say your answer before choosing an option."],
      short_typed_recall: ["Recall the missing form", "short answers", "Review the example, then type the form from memory."],
    };
    const [title, label, cue] = Object.hasOwn(cues, focus.feature) ? cues[focus.feature] : cues[focus.task] || cues.short_typed_recall;
    $("sum-title").textContent = uiLang === "fr" ? title : title;
    $("sum-message").textContent = focus.attempts === 1
      ? `Start with the item you needed help or another try on. ${cue}`
      : `You got ${focus.unaided} of ${focus.attempts} ${label} right on the first try without help. ${cue}`;
  }
  const recapRule = delayed ? "" : completedSkill?.one_sentence_rule || "";
  $("sum-recap").textContent = recapRule
    ? (uiLang === "fr"
      ? `Récapitulatif : dites une phrase à voix haute avec « ${recapRule} ».`
      : `Recap: say one sentence aloud using « ${recapRule} ».`)
    : "";
  const metrics = [
    [uiT("metric_unaided", "Unaided first tries"), sum.total_skill_items && `${sum.independent_first_correct}/${sum.total_skill_items}`],
    [uiT("metric_sentences", "Independent sentences"), sum.independent_sentence_total && `${sum.independent_sentence_unaided_first}/${sum.independent_sentence_total}`],
    [uiT("metric_self", "Self-assessed"), sum.self_assessed_total && `${sum.self_assessed_completed}/${sum.self_assessed_total}`],
    [uiT("metric_retries", "Retries"), sum.retries_count], [uiT("metric_assisted", "Assisted"), sum.hints_used_count],
  ];
  $("sum-badges").innerHTML = metrics.filter(([,value]) => value).map(([name,value]) =>
    `<span class="badge">${escapeHtml(name)}: <strong>${value}</strong></span>`).join("");
  $("btn-sum-continue").textContent = uiT("finish_session", "Finish session");
  $("btn-sum-continue").onclick = () => { goHome(); };
  const recommendation = nextPractice();
  const nextBtn = $("btn-sum-next");
  if (nextBtn) {
    nextBtn.hidden = !repair && !recommendation?.run;
    nextBtn.textContent = repair
      ? (uiLang === "fr" ? "Retravailler la difficulté" : "Practise the missed pattern")
      : `${uiT("next_step", "Next step")}: ${recommendation.label}`;
    const next = repair ? {choice:"repair", actionId:`repair:${repair}`, skill:{id:sum.skill_id}, eligible:recommendation.eligible | 32,
      run:() => startPractice(sum.skill_id, "targeted", false, repair)} : recommendation;
    offerDecision(next, "summary");
    nextBtn.onclick = () => runDecision(next, "summary");
  }
  $("btn-sum-own-sentence").onclick = openOwnSentenceDialog;
  nextBtn.focus();
}


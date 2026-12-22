function moduleReadings(sk) {
  const kind = sk.id.endsWith("_savoirs") ? "savoirs" : "dialogue";
  return immState.readings.filter(r => r.episode === sk.episode && r.section_kind === kind);
}

function reviewed(r) {
  if (r?.reviewed === true || r?.reviewed === 1) return true;
  return localStorage.getItem("reviewed:" + r?.id) === "1";
}

async function setContentProgress(payload) {
  try {
    const res = await apiFetch("/api/content/progress", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(payload),
    });
    if (!res.ok) return null;
    return await res.json();
  } catch (_) {
    return null;
  }
}

async function toggleReadingReviewed(r, sk, guided) {
  const current = decision;
  const next = guided || !reviewed(r);
  const result = await setContentProgress({
    content_type: "reading",
    content_id: r.id,
    status: next ? "reviewed" : "viewed",
    skill_id: sk?.id || (r.episode ? `sofad_cxn2_sa${r.episode}${["savoirs","vocab"].includes(r.section_kind) ? "_savoirs" : ""}` : null),
    episode: r.episode ?? null,
    title: r.title,
    source_ref: r.source_ref,
  });
  if (!result) return false;
  r.reviewed = next;
  if (next) localStorage.setItem("reviewed:" + r.id, "1");
  else localStorage.removeItem("reviewed:" + r.id);
  if (guided) {
    if (current === decision) await completeContentStep();
    return true;
  }
  if (next && result?.recall) {
    r._lastRecall = result.recall;
    openContentRecall(result.recall, {
      title: uiT("recall_reading_title", "Now recall one word from this passage"),
    });
  }
  loadPracticeHome();
  return true;
}

const workbook = $("workbook");
let workbookRequest = 0;
function clearWorkbook() {
  workbookRequest++;
  $("wb-audio").querySelectorAll("audio").forEach(a => a.pause());
  $("wb-audio").replaceChildren();
  $("wb-sheet").replaceChildren();
  $("wb-frame").classList.remove("a3");
  $("wb-expand").hidden = true;
}
workbook.onclose = clearWorkbook;
$("wb-close").onclick = () => workbook.close();
$("wb-pages").onchange = () => showWorkbookPage();
$("wb-clear").onclick = () => {
  if (confirm("Clear your answers on this page?")) showWorkbookPage(true);
};

function workbookRef(r) {
  if (!isSofadSkill(r?.skill)) return null;
  const source = r.exercise.source_note || "";
  const match = source.match(/SA(\d+).*?cahier PDF p\.\s*(\d+)/i);
  if (!match || Number(match[1]) !== r.skill.episode) return null;
  const audio = source.match(/· A(\d+)\/([a-z]\d*)\b/i);
  return { sa:Number(match[1]), page:Number(match[2]), track:Number(audio?.[1]) || null,
    activity:audio ? ` · A${audio[1]}${audio[2].length === 1 ? ` (${audio[2]})` : ""}` : "" };
}

async function guideIntro(r) {
  const box = $("guided-lesson"), start = $("btn-start-after-learn"), book = $("learn-workbook");
  box.replaceChildren();
  box.hidden = book.hidden = true;
  $("learn-default").hidden = false;
  start.className = "btn primary";
  start.textContent = "Start practice";
  start.focus();
  const ref = workbookRef(r);
  if (!ref || r.set.familiar_entry || r.set.slots[r.set.current_idx]?.is_review) return;
  const plural = ref.sa === 1 && (ref.page === 22 ||
    (r.skill.id.endsWith("_savoirs") && r.set.mode === "standard" && !localStorage.getItem("guided:sa1:plural")));
  const destination = plural ? {sa:1, page:22, track:3, activity:" · A3"} : ref;
  const listening = ref.track && r.exercise.prompt_audio && ref.page === destination.page &&
    ref.track === destination.track;
  const next = () => {
    book.textContent = `${listening ? "Optional: workbook" : "Try workbook"} p. ${destination.page}${destination.activity}`;
    book.className = listening ? "btn link" : "btn primary";
    book.hidden = false;
    book.onclick = () => openWorkbook(destination.sa, destination, dismissLearnCard);
    start.className = listening ? "btn primary" : "btn link";
    start.textContent = listening ? "Start graded listening" : "Go straight to practice";
  };
  if (!plural && (listening || r.set.mode === "targeted")) next();
  if (!plural && !r.skill.id.endsWith("_savoirs")) return;
  const readings = await fetchSofadReadings(ref.sa).catch(() => []);
  if (pState.runner !== r || !$("practice-runner-card").classList.contains("teaching")) return;
  const lesson = readings.find(x => x.section_kind === "savoirs" && x.episode === ref.sa &&
    Number(x.source_ref.match(/p\.\s*(\d+)/i)?.[1]) === (plural ? 21 : ref.page));
  if (!lesson) return;
  if (!plural) {
    box.innerHTML = `<h2 lang="fr">${escapeHtml(lesson.title)}</h2>
      <div class="reading-body" lang="fr">${renderReadingBodyHtml(lesson.body_fr, {sourceRef:lesson.source_ref}, lesson.section_kind)}</div>
      <p class="lesson-note">${escapeHtml(lesson.source_ref)} · Close the rule and recall one example before answering.</p>
      <div class="quiet-actions">
        <button type="button" class="btn link" data-guided-ask>Ask AI</button>
        <button type="button" class="btn link" data-guided-note>Feedback</button>
      </div>`;
    box.querySelector("[data-guided-ask]").onclick = () => openAskDialog(askContextForView());
    box.querySelector("[data-guided-note]").onclick = openFeedbackDialog;
    $("learn-default").hidden = true;
    box.hidden = false;
    await recordVisibleReading(box, lesson);
    return;
  }
  box.innerHTML = `<h2 lang="fr">${escapeHtml(lesson.title)}</h2>
    <p class="lesson-note">Read the rule, then recall the plural with its article. Next: listening on page 22.</p>
    <div class="reading-body" lang="fr">${renderReadingBodyHtml(lesson.body_fr, {sourceRef:lesson.source_ref}, lesson.section_kind)}</div>`;
  if (!addPluralRecall(box, () => {
    localStorage.setItem("guided:sa1:plural","1");
    box.innerHTML = "<h2>Listen for the article</h2><p>On page 22, try A3. Listen for the article before the noun, then complete the sentence.</p>";
    next();
    (listening ? start : book).focus();
  })) return next();
  $("learn-default").hidden = true;
  box.hidden = false;
  recordVisibleReading(box, lesson);
  start.className = "btn link";
  start.textContent = "Go straight to practice";
  if (document.activeElement === start) box.querySelector(".recall-pair button").focus({preventScroll:true});
}

async function openWorkbook(sa, ref = null, resume = null) {
  clearWorkbook();
  stopPracticeAudio();
  const token = workbookRequest;
  $("wb-title").textContent = `SOFAD · SA${sa}` + (ref ? ` · p. ${ref.page}${ref.activity}` : "");
  $("wb-pages").hidden = $("wb-clear").hidden = Boolean(ref);
  $("wb-continue").hidden = $("wb-guide").hidden = !ref;
  $("wb-continue").textContent = resume === dismissLearnCard ? "Continue to practice" : "Back to my answer";
  $("wb-continue").onclick = () => { workbook.close(); resume?.(); };
  $("wb-guide").textContent = ref?.track ? `Play A${ref.track}. Complete the activity, then return to practise from memory.` : "Try the activity, then return to practise from memory.";
  $("wb-pages").replaceChildren();
  $("wb-status").textContent = "Loading";
  workbook.showModal();
  try {
    const response = await apiFetch(`/api/lessons/workbook/sa${sa}`);
    if (!response.ok) throw Error();
    const {pages} = await response.json();
    if (token !== workbookRequest) return;
    for (const {page, training, tracks} of pages) {
      const label = [`p. ${page}`, training ? "Entraînez-vous" : "", ...tracks.map(a => `A${a}`)];
      $("wb-pages").add(new Option(label.filter(Boolean).join(" · "), page));
    }
    const index = pages.findIndex(p => ref ? Number(p.page) === ref.page : p.training);
    if (ref && index < 0) throw Error();
    $("wb-pages").selectedIndex = Math.max(0, index);
    await showWorkbookPage(false, ref, resume === dismissLearnCard);
  } catch {
    if (token === workbookRequest) $("wb-status").textContent = "Workbook unavailable. Close and retry.";
  }
}

async function showWorkbookPage(reset = false, ref = null, preparing = false) {
  clearWorkbook();
  const token = workbookRequest;
  const n = $("wb-pages").value;
  workbook.scrollTop = 0;
  $("wb-status").textContent = "Loading";
  try {
    const response = await apiFetch(`/api/lessons/workbook/${n}`);
    if (!response.ok) throw Error();
    const data = await response.json();
    if (token !== workbookRequest) return;
    const key = `workbook:${data.source}:${n}`;
    if (reset) localStorage.removeItem(key);
    const answers = JSON.parse(localStorage.getItem(key) || "{}");
    $("wb-status").textContent = "Ungraded · answers saved on this device. Scroll across to see the full page.";
    for (const track of data.tracks) {
      if (ref?.track && Number(track.number) !== ref.track) continue;
      const row = document.createElement("div");
      row.innerHTML = `<div class="lesson-nav"><strong></strong><audio controls preload="none" style="max-width:100%"></audio><details><summary>Check transcript</summary><p></p></details></div>`;
      row.querySelector("strong").textContent = `A${track.number}`;
      const player = row.querySelector("audio");
      player.src = `/api/player/audio/${encodeURIComponent(track.id)}`;
      player.onplay = () => workbook.querySelectorAll("audio").forEach(a => { if (a !== player) a.pause(); });
      row.querySelector("p").textContent = track.text;
      if (preparing) row.querySelector("details").remove();
      $("wb-audio").append(row);
    }
    const sheet = $("wb-sheet");
    $("wb-frame").parentElement.scrollLeft = 0;
    if (ref?.sa === 1 && ref.page === 22 && ref.track === 3 && data.fields.length === 14 &&
        data.fields.slice(0,5).every(f => f.check) && data.fields.slice(5).every(f => !f.check)) {
      $("wb-frame").classList.add("a3");
      $("wb-expand").hidden = false;
      $("wb-expand").textContent = "Show full page";
      $("wb-expand").onclick = () => {
        const focused = $("wb-frame").classList.toggle("a3");
        $("wb-expand").textContent = focused ? "Show full page" : "Focus on A3";
        $("wb-frame").parentElement.scrollLeft = 0;
      };
    }
    const image = new Image();
    image.alt = `SOFAD Connexion 2 · SA${data.sa} · p. ${n}`;
    image.src = `data:image/jpeg;base64,${data.image}`;
    sheet.append(image);
    sheet.parentElement.scrollLeft = 0;
    if (data.operation === "circle") {
      $("wb-status").textContent = "Ungraded · tap a letter or word to circle it, then tap the circle to remove it. Saved on this device.";
      image.style.cursor = "crosshair";
      const marks = answers.marks ||= [];
      function drawMark(mark) {
        const button = document.createElement("button");
        button.className = "wb-circle";
        button.setAttribute("aria-label", "Remove circle");
        button.style.left = `${mark.x}%`;
        button.style.top = `${mark.y}%`;
        button.onclick = () => {
          marks.splice(marks.indexOf(mark), 1);
          button.remove();
          localStorage.setItem(key, JSON.stringify(answers));
        };
        sheet.append(button);
      }
      marks.forEach(drawMark);
      image.onclick = e => {
        const mark = {x:100*e.offsetX/image.width, y:100*e.offsetY/image.height};
        marks.push(mark);
        drawMark(mark);
        localStorage.setItem(key, JSON.stringify(answers));
      };
    } else if (data.operation === "dialogue") {
      const draft = document.createElement("textarea");
      draft.className = "field";
      draft.placeholder = "Write both turns for each picture, then say them aloud.";
      draft.value = answers.dialogue || "";
      draft.oninput = () => localStorage.setItem(key, JSON.stringify({dialogue:draft.value}));
      $("wb-audio").append(draft);
    }
    setContentProgress({
      content_type: "workbook_page",
      content_id: `sa${data.sa}:p${n}`,
      status: "viewed",
      episode: data.sa,
      source_ref: `SOFAD CXN-2 · SA${data.sa} · p. ${n}`,
    });
    data.fields.forEach(({check, box:[x,y,w,h]}, i) => {
      const field = document.createElement(check || h < 4 ? "input" : "textarea");
      field.setAttribute("aria-label", `Page ${n}, réponse ${i+1}`);
      field.style.cssText = `left:${x}%;top:${y}%;width:${w}%;height:${h}%`;
      if (check) {
        field.type = "checkbox";
        field.checked = Boolean(answers[i]);
      } else field.value = answers[i] || "";
      field.oninput = () => {
        answers[i] = check ? field.checked : field.value;
        localStorage.setItem(key, JSON.stringify(answers));
      };
      sheet.append(field);
    });
  } catch {
    if (token === workbookRequest) $("wb-status").textContent = "Could not load this page. Choose another page or retry.";
  }
}

function renderModule(card, ep, skills, current) {
  card.innerHTML = `<strong class="source-title">Module ${ep.episode} · ${escapeHtml(ep.title)}</strong>
    <div class="lesson-note">A1 · SA ${ep.episode} · ${escapeHtml(ep.situation)}</div>
    <button class="btn workbook-open">Workbook · self-check</button>
    <div class="module-track"></div>`;
  card.querySelector(".workbook-open").onclick = () => openWorkbook(ep.episode);
  const track = card.querySelector(".module-track");
  skills.forEach((sk, i) => {
    const grammar = sk.id.endsWith("_savoirs");
    const readings = moduleReadings(sk);
    const pending = readings.find(r => !reviewed(r));
    const active = sk.id === ownerId();
    const status = sk.verified_mastery ? "Verified" : sk.advanced ? "Advanced · mastery pending"
      : sk.status === "skipped" ? "Skipped" : active ? "In progress" : `${sk.sets_completed || 0} sets completed`;
    track.insertAdjacentHTML("beforeend", `
      <div class="module-stop ${readings.length && !pending ? "done" : ""}" data-step="${2*i+1}">
        <strong>${grammar ? "Review grammar" : "Listen and read"}</strong>
        <div class="lesson-note">${readings.length ? `${readings.filter(reviewed).length} of ${readings.length} reviewed on this device` : "Textbook"}</div>
        <button class="btn read-step">Open lesson</button>
      </div>
      <div class="module-stop ${sk.advanced || sk.verified_mastery ? "done" : ""}" data-step="${2*i+2}" ${sk === current ? 'aria-current="step"' : ""}>
        <strong>${grammar ? "Practice mixed grammar" : "Practice listening"}</strong>
        <div class="lesson-note">${escapeHtml(practiceReason(sk))}</div>
        <div class="path-step">${status} · ${sk.exercise_count} exercises</div>
      </div>`);
    const practice = track.lastElementChild;
    const read = practice.previousElementSibling;
    read.querySelector("button").onclick = () => openLesson(sk, true);
  });
}

function fmtRecallDate(iso) {
  if (!iso) return "";
  try {
    return new Date(iso).toLocaleString(uiLang === "fr" ? "fr-CA" : "en-CA", { month: "short", day: "numeric", hour: "2-digit", minute: "2-digit" });
  } catch (_) {
    return String(iso);
  }
}

function groupedRecallQueue(lp) {
  const queue = lp?.recall_queue || [];
  const ranked = [];
  const groups = new Map();
  for (const item of queue) {
    if (item.kind !== "practice_review") {
      ranked.push(item);
      continue;
    }
    const key = item.skill_id || item.id;
    let group = groups.get(key);
    if (!group) {
      group = {
        id: item.grouped && item.id ? item.id : `practice-group:${key}`,
        kind: "practice_review",
        grouped: true,
        skill_id: item.skill_id || null,
        skill_title: item.skill_title || item.title || "Practice review",
        due_count: 0,
        due_at: item.due_at || "",
        prompts: [],
      };
      groups.set(key, group);
      ranked.push(group);
    }
    group.due_count = Math.max(group.due_count + (item.grouped ? 0 : 1), Number(item.due_count || 0));
    if (item.due_at && (!group.due_at || item.due_at < group.due_at)) group.due_at = item.due_at;
    if (item.prompt) group.prompts.push(item.prompt);
  }
  return ranked;
}

const RECALL_OPENER_MAX_ITEMS = 5;
const RECALL_OPENER_BUDGET_MS = 3 * 60 * 1000;
let recallState = {
  items: [], idx: 0, results: [], startedAt: 0, maxMs: null, maxItems: RECALL_OPENER_MAX_ITEMS,
  opener: false, onlyCustom: false, title: "", totalDue: 0, remainingDue: 0,
  generation: 0, encounter_id: null,
};

function recallItemFromProgress(recall, fallback = {}) {
  if (!recall?.exercise_id) return null;
  return { ...recall, ...fallback, id: `content:${recall.exercise_id}`, kind: "content_recall" };
}

function openContentRecall(recall, opts = {}) {
  const item = recallItemFromProgress(recall, opts.item || {});
  if (!item) return false;
  openRecallQueue(item.id, item, {
    onlyCustom: true,
    title: opts.title || uiT("recall_reading_title", "Now recall one word from this passage"),
  });
  return true;
}

function recallHasExpired(state = recallState) {
  return Boolean(state.maxMs && Date.now() - state.startedAt >= state.maxMs);
}

function recordRecallResult(kind, unaided) {
  recallState.results.push({ kind, unaided: Boolean(unaided) });
}

function invalidateRecallPresentation() {
  recallState.generation++;
  recallState.encounter_id = null;
}

function closeRecall(reloadHome = true) {
  invalidateRecallPresentation();
  const dialog = $("recall-dialog");
  if (dialog.open) dialog.close();
  if (reloadHome) loadPracticeHome();
}

async function showRecallSummary() {
  const state = recallState;
  if (state.opener) endDecision(state.results.length > 0);
  const results = state.results;
  const answered = results.length;
  if (state.opener && answered) {
    finishWarmup();
    const generation = state.generation;
    $("recall-body").replaceChildren();
    await loadPracticeHome();
    if (state !== recallState || state.generation !== generation || !$("recall-dialog").open) return;
  }
  const unaided = results.filter((r) => r.unaided).length;
  const remaining = Math.max(0, state.remainingDue || 0);
  $("recall-heading").textContent = state.opener
    ? uiT("recall_warmup_complete", "Warm-up complete")
    : uiT("recall_complete", "Recall complete");
  const meta = [];
  if (answered) meta.push(`${answered} ${uiT("recalled_items", answered === 1 ? "item" : "items")}`);
  const checked = results.filter(r => r.kind === "content").length;
  if (checked) meta.push(`${unaided}/${checked} ${uiT("unaided", "unaided")}`);
  if (answered > checked) meta.push(`${answered - checked} ${uiT("metric_self", "self-assessed")}`);
  const elapsed = state.startedAt ? Math.max(0, Math.round((Date.now() - state.startedAt) / 1000)) : 0;
  const timeLabel = elapsed >= 10 ? ` · ${elapsed < 60 ? `${elapsed}s` : `${Math.round(elapsed / 60)} min`}` : "";
  const next = state.opener && !state.onlyCustom ? nextPractice({afterRecall:true}) : null;
  $("recall-body").innerHTML = `<div class="lesson-note" id="recall-summary-meta">${escapeHtml(meta.join(" · ") || uiT("recall_nothing", "Nothing due."))}${timeLabel}</div>
    <p style="font-weight:600;margin:0.45rem 0 0.7rem;">${escapeHtml(remaining ? uiT("recall_remaining_note", "The rest stays queued for later.") : uiT("recall_done_note", "Saved for the next spaced review."))}</p>
    <div class="lesson-nav" style="justify-content:flex-start;gap:0.5rem;flex-wrap:wrap;">
      ${next ? `<button type="button" id="recall-continue-practice" class="btn primary">${escapeHtml(next.label)}</button>` : ""}
      <button type="button" id="recall-done" class="btn${state.opener && !state.onlyCustom ? "" : " primary"}">${escapeHtml(uiT("done", "Done"))}</button>
    </div>`;
  const cont = $("recall-continue-practice");
  if (cont) {
    offerDecision(next, "handoff");
    cont.onclick = () => { closeRecall(false); runDecision(next, "handoff"); };
  }
  $("recall-done").onclick = () => closeRecall(true);
}

async function completeContentStep() {
  endDecision(true);
  await loadPracticeHome();
  if ($("view-listen").classList.contains("active")) await goHome();
}

async function openReadingById(id) {
  const current = decision;
  await loadReadings();
  if (decision !== current) return;
  const list = lessonPages(immState.readings);
  const target = list.find(r => r.id === id) || list.find(r => r.id.startsWith(id + ":"));
  if (!target) {
    endDecision(false);
    $("ph-sub").textContent = "Couldn’t open this passage. Please try again.";
    return;
  }
  immState.lessonSkill = null;
  immState.nextUnread = false;
  immState.sub = "reader";
  $("reader-sa-select").value = "ALL";
  $("reader-kind-select").value = "ALL";
  sessionStorage.setItem("lesson:last", target.id);
  await switchView("view-listen");
  if (current === decision && immState.sub === "reader" && $("view-listen").classList.contains("active")) {
    startedDecision();
    $("reader-list").scrollIntoView({ block: "start" });
  }
}

function startContextualSpeaking(stop) {
  immState.sub = "speak";
  speakCustomPrompt = stop.prompt || "";
  speakContext = {
    content_type: "speaking_prompt",
    content_ref: stop.content_ref || null,
    objective_id: stop.objective_id || null,
    skill_id: stop.skill_id || null,
  };
  switchView("view-listen");
  startedDecision();
  $("btn-speak-start-60").focus();
}

async function renderRecallCurrent() {
  const state = recallState;
  const generation = ++state.generation;
  state.encounter_id = null;
  const isCurrent = () => state === recallState && generation === state.generation && $("recall-dialog").open;
  if (state.idx >= state.items.length || recallHasExpired(state)) {
    state.remainingDue = Math.max(0, (state.totalDue || state.items.length) - state.idx);
    showRecallSummary();
    return;
  }
  const item = state.items[state.idx];
  const body = $("recall-body");
  const baseTitle = state.title || (state.opener
    ? uiT("recall_warmup_title", "3-minute recall warm-up")
    : uiT("recall_heading", "Recall an earlier lesson"));
  $("recall-heading").textContent = `${baseTitle} · ${state.idx + 1}/${state.items.length}`;
  const advanceRecall = () => {
    state.generation++;
    state.encounter_id = null;
    state.idx += 1;
    if (state.idx >= state.items.length || recallHasExpired(state)) {
      state.remainingDue = Math.max(0, (state.totalDue || state.items.length) - state.idx);
      showRecallSummary();
    } else {
      void renderRecallCurrent();
    }
  };
  const openerMinutes = Math.round((state.maxMs || RECALL_OPENER_BUDGET_MS) / 60000);
  const openerMeta = uiLang === "fr"
    ? `Environ ${openerMinutes} min · ${state.maxItems} éléments maximum`
    : `About ${openerMinutes} min · ${state.maxItems} items max`;
  const metaLine = state.opener
    ? `<div class="lesson-note" id="recall-session-meta">${escapeHtml(openerMeta)}</div>`
    : "";
  if (item.kind === "content_recall") {
    body.innerHTML = `${metaLine}<div class="lesson-note" role="status">Loading…</div>
      <button id="recall-skip" class="btn link" type="button">${escapeHtml(uiT("next", "Next"))}</button>`;
    $("recall-skip").onclick = advanceRecall;
    let presentation;
    try {
      const res = await apiFetch("/api/recall/content/present", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ exercise_id: item.exercise_id }),
      });
      if (!isCurrent() || state.items[state.idx] !== item) return;
      if (!res.ok) throw new Error();
      presentation = await res.json();
    } catch (_) {
      if (isCurrent() && state.items[state.idx] === item) {
        body.innerHTML = `${metaLine}<div class="lesson-note" role="status">${escapeHtml(uiT("could_not_save_retry", "Couldn’t save your answer. Retry."))}</div>`;
      }
      return;
    }
    if (!isCurrent() || state.items[state.idx] !== item) return;
    Object.assign(item, presentation.recall || {}, {
      encounter_id: presentation.encounter_id,
      presented_at: presentation.presented_at,
    });
    state.encounter_id = item.encounter_id;
    body.innerHTML = `${metaLine}<div class="lesson-note">${escapeHtml(item.source_type || "content")} · ${escapeHtml(item.source_ref || "")}</div>
      <p style="font-weight:700;margin:0.4rem 0 0.25rem;">${escapeHtml(item.title || uiT("recall_from_memory", "Recall from memory"))}</p>
      <p lang="fr" style="font-size:1.05rem;margin:0.45rem 0;">${escapeHtml(item.before || "")}<span class="blank-pill">___</span>${escapeHtml(item.after || "")}</p>
      <input id="recall-content-input" class="practice-input" lang="fr" placeholder="${escapeHtml(uiT("recall_type_word", "Type the missing word…"))}" autocomplete="off" autocorrect="off" spellcheck="false">
      <div style="display:flex;flex-wrap:wrap;gap:0.5rem;margin-top:0.5rem;">
        <button id="recall-content-check" class="btn primary" type="button">${escapeHtml(uiT("check", "Check"))}</button>
        <button id="recall-content-hint" class="btn link" type="button">${escapeHtml(uiT("hint", "Hint"))}</button>
        <button id="recall-skip" class="btn link" type="button">${escapeHtml(uiT("next", "Next"))}</button>
      </div>
      <div id="recall-hint" class="lesson-note" style="margin-top:0.35rem;"></div>
      <div id="recall-result" role="status" style="margin-top:0.5rem;"></div>`;
    const input = $("recall-content-input");
    let usedHint = false;
    $("recall-content-hint").onclick = () => {
      usedHint = true;
      $("recall-hint").textContent = item.hint || "";
    };
    $("recall-skip").onclick = advanceRecall;
    let checking = false;
    const check = async () => {
      if (checking || !item.exercise_id) return;
      if ($("recall-content-check").dataset.checked === "1") return advanceRecall();
      const text = input.value.trim();
      if (!text) return input.focus();
      checking = true;
      try {
        const res = await apiFetch("/api/recall/content/check", {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({ exercise_id: item.exercise_id, response_text: text, used_hint: usedHint,
            encounter_id: item.encounter_id }),
        });
        if (!isCurrent() || state.items[state.idx] !== item || !input.isConnected) return;
        if (!res.ok) {
          $("recall-result").textContent = uiT("could_not_save_retry", "Couldn’t save your answer. Retry.");
          return;
        }
        const data = await res.json();
        if (!isCurrent() || state.items[state.idx] !== item || !input.isConnected) return;
        const ok = data.grade?.passed;
        recordRecallResult("content", ok && !usedHint);
        $("recall-result").innerHTML = `<div style="font-weight:700;">${ok ? escapeHtml(uiT("correct_exclaim", "Correct!")) : escapeHtml(uiT("not_quite", "Not quite."))} <strong lang="fr">${escapeHtml(data.target_word || "")}</strong></div>
          <div class="lesson-note">${escapeHtml(data.full_transcript || "")}</div>`;
        input.readOnly = true;
        $("recall-content-check").dataset.checked = "1";
        $("recall-content-check").textContent = uiT("next", "Next");
        if (state.onlyCustom) loadPracticeHome();
      } finally {
        checking = false;
      }
    };
    $("recall-content-check").onclick = check;
    input.onkeydown = (e) => {
      if (e.key === "Enter" && !e.isComposing) {
        e.preventDefault();
        $("recall-content-check").click();
      }
    };
    input.focus();
  } else if (item.kind === "comprehension_recall") {
    body.innerHTML = `${metaLine}<div class="lesson-note">${escapeHtml(item.clip_title || "Podcast")} · ${escapeHtml(item.source_ref || "")}</div>
      <audio controls preload="none" crossorigin="use-credentials" src="${escapeHtml(item.audio_url || "")}" style="width:100%;margin:0.4rem 0;"></audio>
      <div class="comprehension-panel"><div class="comprehension-head"><strong>Questions de compréhension</strong><span class="badge">${escapeHtml(uiT("self_check_ai_draft", "Self-check · AI draft"))}</span></div>
      ${comprehensionQuestionHtml(item, 0, { sourceRef: item.source_ref, clipId: item.clip_id })}
      </div>`;
    const card = body.querySelector(".comprehension-q");
    if (card) wireComprehensionCard(card, item.clip_id, item, {
      isCurrent,
      onStale: () => closeRecall(),
      onGraded: (data) => {
        recordRecallResult("comprehension", false);
        advanceRecall();
        if (!state.opener || (state.idx < state.items.length && !recallHasExpired(state))) loadPracticeHome();
      },
    });
  } else if (item.kind === "saved_phrase") {
    const fr = uiLang === "fr";
    body.innerHTML = `${metaLine}<div class="lesson-note">${fr ? "Dites la phrase en français de mémoire." : "Say the phrase in French from memory."}</div>
      <p>${escapeHtml(item.english_gloss || item.source_ref || uiT("saved_phrase", "Saved phrase"))}</p>
      <button type="button" class="btn primary" id="recall-reveal-phrase">${fr ? "Comparer ma réponse" : "Check my answer"}</button>
      <div id="recall-phrase-check" hidden>
      <p lang="fr" style="font-size:1.15rem;font-weight:700;margin:0.45rem 0 0.25rem;"></p>
      <div class="lesson-note">${fr ? "Avez-vous retrouvé la phrase avant de la voir ?" : "How well did you recall it before looking?"}</div>
      <div style="display:flex;flex-wrap:wrap;gap:0.45rem;margin-top:0.55rem;">
        <button type="button" class="btn" data-recall-rate="1">${escapeHtml(uiT("again", "Again"))}</button>
        <button type="button" class="btn" data-recall-rate="2">${escapeHtml(uiT("hard", "Hard"))}</button>
        <button type="button" class="btn" data-recall-rate="3">${escapeHtml(uiT("good", "Good"))}</button>
        <button type="button" class="btn" data-recall-rate="4">${escapeHtml(uiT("easy", "Easy"))}</button>
      </div><div role="status" id="phrase-save-status"></div></div>`;
    const ratings = body.querySelectorAll("[data-recall-rate]");
    $("recall-reveal-phrase").onclick = () => {
      $("recall-reveal-phrase").remove();
      const panel = $("recall-phrase-check");
      panel.querySelector("p").textContent = item.french_phrase || "";
      panel.hidden = false;
      ratings[0].focus();
    };
    $("recall-reveal-phrase").focus();
    ratings.forEach((btn) => {
      btn.onclick = async () => {
        ratings.forEach(b => { b.disabled = true; });
        const res = await apiFetch(`/api/missed-phrases/${encodeURIComponent(item.phrase_id)}/review`, {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({ grade: Number(btn.dataset.recallRate) }),
        }).catch(() => null);
        if (state !== recallState || !btn.isConnected) return;
        if (!res?.ok) {
          ratings.forEach(b => { b.disabled = false; });
          $("phrase-save-status").textContent = uiT("could_not_save_retry", "Couldn’t save your answer. Retry.");
          return;
        }
        recordRecallResult("phrase", false);
        advanceRecall();
      };
    });
  }
}

function openRecallQueue(focusId = null, customItem = null, opts = {}) {
  let items = groupedRecallQueue(pState.home?.learning_path);
  if (customItem && !items.some((x) => x.id === customItem.id || x.exercise_id === customItem.exercise_id)) {
    items.unshift(customItem);
  }
  if (focusId) {
    const found = items.findIndex((x) => x.id === focusId || x.exercise_id === focusId || x.phrase_id === focusId);
    if (found >= 0) {
      const [picked] = items.splice(found, 1);
      items.unshift(picked);
    }
  }
  if (!items.length) {
    if ((pState.home?.due_reviews_count || 0) > 0) startPractice(null, "delayed_review", false);
    return;
  }
  const totalDue = items.length;
  const openerMaxItems = opts.maxItems ?? RECALL_OPENER_MAX_ITEMS;
  const openerBudgetMs = opts.budgetMs ?? RECALL_OPENER_BUDGET_MS;
  let visible = items;
  let remainingDue = 0;
  if (opts.onlyCustom && customItem) {
    visible = [customItem];
  } else if (opts.opener) {
    // A practice group is itself a capped review set. Never append a
    // full set (including chat follow-ups) to a short recall session.
    const first = items.find(item => item.kind !== "chat_focus");
    if (first?.kind === "practice_review") {
      return startPractice(first.skill_id, "delayed_review", false);
    }
    visible = items.filter(item => !["practice_review", "chat_focus"].includes(item.kind))
      .slice(0, openerMaxItems);
    if (!visible.length) return;
    remainingDue = totalDue - visible.length;
  }
  recallState = {
    items: visible,
    idx: 0,
    results: [],
    startedAt: Date.now(),
    maxMs: opts.opener ? openerBudgetMs : null,
    maxItems: openerMaxItems,
    opener: Boolean(opts.opener),
    onlyCustom: Boolean(opts.onlyCustom),
    title: opts.title || "",
    totalDue: opts.onlyCustom ? 1 : totalDue,
    remainingDue,
    generation: 0,
    encounter_id: null,
  };
  if (!$("recall-dialog").open) $("recall-dialog").showModal();
  if (opts.opener) startedDecision();
  void renderRecallCurrent();
}

$("recall-close").onclick = () => {
  invalidateRecallPresentation();
  $("recall-dialog").close();
};
$("recall-dialog").addEventListener("close", () => {
  invalidateRecallPresentation();
  if (decision?.choice === "warmup" && decision.status === "started") endDecision(false);
  $("recall-body").replaceChildren();
});

const sourcePractice = (() => {
  const el = (name) => $(`source-practice-${name}`);
  const panel = $("source-practice");
  const path = $("view-sequence");
  const band = $("band-select");
  const filters = { policy: el("policy"), audio: el("audio-policy"), mode: el("mode") };
  const storageKey = "languages_source_practice";
  const preferences = () => Object.fromEntries(
    Object.entries(filters).map(([name, select]) => [name, select.value])
  );
  try {
    const saved = JSON.parse(localStorage.getItem(storageKey));
    for (const [name, select] of Object.entries(filters)) {
      if ([...select.options].some((option) => option.value === saved?.[name])) {
        select.value = saved[name];
      }
    }
  } catch (_) { /* Keep the defaults if preferences cannot be read. */ }

  const recording = el("recording");
  const start = el("start");
  const answer = el("answer");
  const source = el("source");
  let generation = 0;
  let activeBand = "";
  let card = null;
  let status = "";
  let due = null;
  let refreshed = false;
  let verdict = "";

  const originLabel = {
    human_original: "original",
    reviewed_adaptation: "adaptation",
    source_matched: "source_matched",
  };
  const text = (key) => uiT(`source_practice_${key}`);
  function renderLanguage() {
    const date = due ? new Date(due) : null;
    const nextDue = date && Number.isFinite(date.valueOf())
      ? `${text("due")} ${date.toLocaleString(uiLang === "fr" ? "fr-CA" : "en-CA")}` : "";
    el("status").textContent = [
      refreshed && status !== "stale" && text("refreshed"),
      status && text(status),
      verdict && `${text(verdict)}. ${text("comparison")}`,
      nextDue,
    ].filter(Boolean).join(" ");
    start.textContent = text(verdict ? "next" : "start");
    if (!card) return;
    el("credit").textContent = [
      card.source_label,
      text(originLabel[card.origin]),
      text(card.audio_origin === "human" ? "human" : "tts"),
    ].filter(Boolean).join(" · ");
    el("prompt").textContent = text(card.mode === "cloze" ? "complete" : "transcribe");
  }

  function lockForm(locked) {
    answer.disabled = el("check").disabled = el("reveal").disabled = locked;
  }

  function clear() {
    ++generation;
    activeBand = "";
    card = due = null;
    status = verdict = "";
    refreshed = false;
    start.hidden = start.disabled = false;
    lockForm(false);
    answer.value = "";
    if (recording.hasAttribute("src")) {
      recording.pause();
      recording.removeAttribute("src");
      recording.load();
    }
    recording.hidden = true;
    el("item").hidden = el("result").hidden = true;
    el("form").hidden = false;
    for (const name of ["credit", "prompt", "context", "attempt", "expected", "attribution"]) {
      el(name).textContent = "";
    }
    source.hidden = true;
    source.removeAttribute("href");
    renderLanguage();
  }

  const isOpen = () => panel.open && path.classList.contains("active");
  const current = (request) => isOpen() && generation === request && band.value === activeBand;
  const syncBand = () => {
    if (activeBand && activeBand !== band.value) clear();
  };

  function webUrl(value) {
    if (!value || typeof value !== "string") return "";
    try {
      const url = new URL(value, location.href);
      return url.protocol === "https:" || (url.protocol === "http:" && url.origin === location.origin)
        ? url.href : "";
    } catch (_) {
      return "";
    }
  }

  function showRecording() {
    if (webUrl(card.audio_url)) {
      recording.src = card.audio_url;
      recording.hidden = false;
    }
  }

  async function load(stale = false) {
    if (!isOpen()) return;
    clear();
    const request = generation;
    activeBand = band.value;
    const query = new URLSearchParams({ ...preferences(), qc_level: activeBand });
    refreshed = stale;
    status = stale ? "stale" : "loading";
    start.disabled = true;
    renderLanguage();
    try {
      const response = await apiFetch(`/api/practice/source?${query}`, { cache: "no-store" });
      if (!response.ok) throw new Error();
      const data = await response.json();
      if (!current(request)) return;
      if (!data.ready) {
        status = ["gap", "caught_up", "unpublished"].includes(data.reason) ? data.reason : "error";
        due = data.next_due_at;
        return;
      }
      card = data.card;
      status = "";
      const cloze = card.mode === "cloze";
      el("context").hidden = !cloze;
      if (cloze) el("context").textContent = `${card.before ?? ""}____${card.after ?? ""}`;
      else showRecording();
      el("item").hidden = false;
      start.hidden = true;
    } catch (_) {
      if (current(request)) status = "error";
    } finally {
      if (current(request)) {
        start.disabled = false;
        renderLanguage();
      }
    }
  }

  async function compare(reveal) {
    const request = generation;
    if (!card || verdict || answer.disabled || !current(request)) return;
    const submitted = reveal ? "" : answer.value.trim();
    if (!reveal && (!submitted || (card.mode === "cloze" && /\s/.test(submitted)))) {
      if (card.mode === "cloze") {
        status = "word";
        renderLanguage();
      }
      answer.focus();
      return;
    }
    lockForm(true);
    status = "checking";
    renderLanguage();
    try {
      const { id, version, release_id, mode, attempts } = card;
      const response = await apiFetch("/api/practice/source/check", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ id, version, release_id, mode, attempts, answer: submitted }),
      });
      if (!current(request)) return;
      if (response.status === 409) {
        void load(true);
        return;
      }
      if (!response.ok) throw new Error();
      const result = await response.json();
      if (!current(request)) return;
      status = "";
      due = result.next_due_at;
      verdict = reveal ? "revealed" : result.matched ? "match" : "different";
      el("attempt-row").hidden = reveal;
      el("attempt").textContent = submitted;
      el("expected").textContent = result.expected;
      el("attribution").textContent = result.credit;
      const link = webUrl(result.source_url);
      if (link) {
        source.href = link;
        source.hidden = false;
      }
      if (card.mode === "cloze") showRecording();
      el("form").hidden = true;
      el("result").hidden = false;
      start.hidden = false;
      answer.value = "";
    } catch (_) {
      if (current(request)) status = "check_error";
    } finally {
      if (current(request)) {
        lockForm(false);
        renderLanguage();
      }
    }
  }

  start.addEventListener("click", () => void load());
  el("form").addEventListener("submit", (event) => {
    event.preventDefault();
    void compare(false);
  });
  el("reveal").addEventListener("click", () => void compare(true));
  for (const select of Object.values(filters)) {
    select.addEventListener("change", () => {
      try {
        localStorage.setItem(storageKey, JSON.stringify(preferences()));
      } catch (_) { /* The current selection still works without storage. */ }
      clear();
    });
  }
  band.addEventListener("change", clear);
  new MutationObserver((records) => {
    if (records.some((record) => record.oldValue !== null)) clear();
  }).observe(panel, { attributeFilter: ["open"], attributeOldValue: true });
  new MutationObserver(() => {
    if (!isOpen() && activeBand) clear();
  }).observe(path, { attributeFilter: ["class"] });
  return { renderLanguage, syncBand };
})();

function renderSequenceView() {
  const h = pState.home;
  if (!h) return;
  syncProfileControls(h);
  sourcePractice.syncBand();
}
$("course-library").ontoggle = () => {
  if ($("course-library").open) renderCourseLibrary();
};

function renderCourseLibrary() {
  const h = pState.home;
  if (!h) return;
  const container = $("sequence-episodes-list");
  container.innerHTML = "";
  const currentId = ownerId() || (!h.all_skills_done && h.current_skill_id);
  const bandFilter = pState.sequenceBandFilter || h.skills.find(s => s.id === currentId)?.cefr_band || "ALL";
  document.querySelectorAll(".seq-band-pill").forEach(btn => btn.classList.toggle("primary", btn.dataset.band === bandFilter));
  const visible = h.skills.filter(sk => bandFilter === "ALL" || sk.cefr_band === bandFilter);
  const current = visible.find(sk => sk.id === currentId);
  if (visible.some(isSofadSkill) && !immState.readings.length) {
    loadReadings().then(() => {
      if (immState.readings.length && $("course-library").open) renderCourseLibrary();
    });
  }
  const guide = $("path-guide");
  guide.innerHTML = `<div><strong>${visible.filter(sk => sk.verified_mastery).length} of ${visible.length} skills verified</strong>
    <div class="lesson-note">${visible.filter(sk => sk.advanced && !sk.verified_mastery).length} advanced with mastery pending · ${visible.filter(sk => sk.status === "skipped").length} skipped</div></div>`;
  if (current) {
    const jump = document.createElement("button");
    jump.className = "btn";
    jump.textContent = `Continue here: ${current.short_label || current.title} ↓`;
    jump.onclick = () => container.querySelector("[aria-current]")?.scrollIntoView({block:"center"});
    guide.append(jump);
  }
  const bandOrder = { A1: 1, A2: 2, B1: 3, B2: 4, C1: 5, C2: 6 };
  const episodes = (h.episodes || [])
    .filter((ep) => bandFilter === "ALL" || ep.cefr_band === bandFilter)
    .slice()
    .sort((a, b) => (bandOrder[a.cefr_band] || 9) - (bandOrder[b.cefr_band] || 9) || a.episode - b.episode);
  episodes.forEach((ep) => {
    const epSkills = (h.skills || [])
      .filter((s) => s.episode === ep.episode && s.cefr_band === ep.cefr_band)
      .slice()
      .sort((a, b) => (a.order_in_episode || 0) - (b.order_in_episode || 0));
    const card = document.createElement("div");
    card.className = "card";
    if (epSkills.includes(current)) card.classList.add("path-current");
    if (isSofadEpisode(ep)) {
      renderModule(card, ep, epSkills, current);
      container.appendChild(card);
      return;
    }
    const rowsHtml = epSkills.map((sk, index) => {
      const stBadge = sk.verified_mastery
        ? `<span class="badge" style="background:#eaf1e4;border-color:#b7c9ad;color:#2f5d43;">Verified${sk.last_set_total ? ` · Last set: ${sk.last_independent_score}/${sk.last_set_total}` : ""}</span>`
        : sk.advanced
        ? `<span class="badge" style="background:#faf4e7;border-color:#e4c48e;color:#8a4b20;">Advanced (${sk.independent_production_status})</span>`
        : sk.status === "skipped"
        ? `<span class="badge">Skipped</span>`
        : sk.status === "in_progress"
        ? `<span class="badge" style="background:#eaf1e4;border-color:#a9c0a0;color:#2f6b4f;">In progress</span>`
        : `<span class="badge">Not started</span>`;
      return `<div class="skill-row" ${sk === current ? 'aria-current="step"' : ""}>
        <div style="flex:1 1 240px;">
          <div class="path-step">${sk === current ? "Current · " : ""}Step ${index + 1} of ${epSkills.length}</div>
          <div style="font-weight:700;">${escapeHtml(sk.title)}</div>
          <div class="lesson-note">${escapeHtml(sk.one_sentence_rule)} · ${sk.exercise_count} exercises</div>
        </div>
        <div style="display:flex;flex-wrap:wrap;gap:0.4rem;align-items:center;">
          ${stBadge}
        </div>
      </div>`;
    }).join("");

    const epPrefix = `Épisode ${ep.episode}`;
    const companion = ep.francium_ref ? ` · <em>${escapeHtml(ep.francium_ref)}</em>` : "";
    card.innerHTML = `<div class="meta-row">
      <span class="source-title">${epPrefix} — ${escapeHtml(ep.title)}</span>
      <div style="display:flex;gap:0.4rem;align-items:center;">
        <span class="badge">${escapeHtml(ep.cefr_band)} / ${escapeHtml(ep.qc_level.toUpperCase())}</span>
      </div>
    </div>
    <div style="font-size:0.84rem;color:var(--muted);margin-bottom:0.55rem;">${escapeHtml(ep.situation)}${companion}</div>
    ${rowsHtml}`;
    container.appendChild(card);
  });

  const roadmapCard = $("upcoming-roadmap-card");
  if (roadmapCard) {
    roadmapCard.style.display = bandFilter === "A1" ? "none" : "block";
  }
  $("upcoming-roadmap-list").innerHTML = (h.upcoming_roadmap || []).map((u) =>
    `<div style="font-size:0.83rem;padding:0.4rem 0;border-top:1px solid var(--border);">
      <strong>${escapeHtml(u.level)} · Ep. ${u.episode} — ${escapeHtml(u.title)}</strong>
      <span style="color:var(--muted);">(${escapeHtml(u.verified_source_ref)}): ${escapeHtml(u.goals_summary)}. <em>${escapeHtml(u.gap_reason)}</em></span>
    </div>`
  ).join("");
}

$("btn-practice-source-toggle").addEventListener("click", () => {
  const d = $("ph-source-drawer");
  d.style.display = d.style.display === "none" ? "block" : "none";
});

$("btn-runner-back").addEventListener("click", async () => {
  finishAttempt();
  resetPracticeAudio();
  pState.stayedOnHome = true;
  const inp = activeInputEl();
  if (pState.runner?.set && inp) {
    await persistAssist({}, inp.value);
  }
  showHomeCard();
  await loadPracticeHome();
  focusHomeAction();
});
$("btn-runner-help").addEventListener("click", async () => {
  const lc = $("runner-learn-card");
  const opening = lc.style.display === "none";
  lc.style.display = opening ? "block" : "none";
  if (opening && $("runner-exercise-stage").style.display !== "none") {
    await persistAssist({ used_hint_or_example: true }, undefined, "lesson");
  }
});
$("btn-runner-source").addEventListener("click", async () => {
  const d = $("runner-source-drawer");
  const opening = d.style.display === "none";
  d.style.display = opening ? "block" : "none";
  if (opening) await persistAssist({used_hint_or_example:true}, activeInputEl()?.value, "lesson");
});
$("btn-start-after-learn").addEventListener("click", dismissLearnCard);
$("btn-ex-check").addEventListener("click", () => submitCheck(null));
$("btn-ex-show-choices").addEventListener("click", async () => {
  if (pState.rewrite || pState.partBuild) return;
  pState.choicesVisible = true;
  $("ex-choices-row").style.display = "flex";
  $("btn-ex-show-choices").style.display = "none";
  await persistAssist({ exposed_choices: true });
  focusPracticeInput();
});
function syncHintButton() {
  const open = $("ex-hint-box").style.display !== "none";
  $("btn-ex-hint").setAttribute("aria-expanded", String(open));
  $("btn-ex-hint").textContent = (open ? (uiLang === "fr" ? "Masquer l’indice" : "Hide hint") : uiT("hint", "Hint")) + " (Alt+H)";
}
$("btn-ex-hint").addEventListener("click", () => {
  const hint = exerciseHintText(pState.runner?.exercise);
  if (!hint || pState.inFlight || pState.awaitingAdvance || pState.rewrite || pState.partBuild) return;
  const box = $("ex-hint-box");
  const show = box.style.display === "none";
  const input = activeInputEl();
  box.textContent = show ? hint : "";
  box.style.display = show ? "block" : "none";
  syncHintButton();
  if (show) persistAssist({ used_hint_or_example: true }, input.value);
  input.focus();
});
$("btn-ex-defer-advance").addEventListener("click", () => advancePractice(false, true));
$("btn-ex-reveal").addEventListener("click", async () => {
  if (pState.inFlight) return;
  if (pState.partBuild) {
    if (pState.partBuild.moveOn) return advancePractice(true, false);
    if (pState.lastGrade) {
      pState.partBuild = null;
      activeInputEl().value = pState.lastCheckedInput;
      await renderFeedback(pState.lastGrade, pState.lastUpdate);
    }
    return;
  }
  if (!pState.diffRevealed && pState.lastGrade) {
    pState.inFlight = true;
    try {
      observeRepair("reveal");
      if (attemptClock?.checked) snapshotAttempt("checked");
      pState.diffRevealed = true;
      await renderFeedback(pState.lastGrade, pState.lastUpdate);
    } finally {
      pState.inFlight = false;
    }
    return;
  }
  advancePractice(true, false);
});
$("btn-ex-listen").addEventListener("click", () => {
  const ex = pState.runner?.exercise;
  if (ex?.prompt_audio) playPracticeAudio(ex.prompt_audio, $("btn-ex-listen"), { toggleIfPlaying:true, role:"prompt" });
  focusPracticeInput();
});

function appendChatMsg(role, text) {
  const box = $("ex-chat-messages");
  const div = document.createElement("div");
  div.style.padding = "0.4rem 0.55rem";
  div.style.borderRadius = "8px";
  div.style.background = role === "user" ? "#eaf1e4" : "#fffdf7";
  div.style.border = "1px solid #e6ded1";
  div.innerHTML = role === "user" ? `<strong>You:</strong> ${escapeHtml(text)}` : escapeHtml(text);
  box.appendChild(div);
  box.scrollTop = box.scrollHeight;
}

$("chat-adapt").checked = localStorage.getItem("chat-adapt") !== "off";
$("chat-adapt").onchange = () => localStorage.setItem("chat-adapt", $("chat-adapt").checked ? "on" : "off");
$("chat-practice").onclick = () => sendPracticeChat(true);
async function sendPracticeChat(practiceLater = false) {
  if (pState.rewrite || pState.partBuild) return;
  const chatInp = $("ex-chat-input");
  const msg = chatInp.value.trim();
  if ((!msg && !practiceLater) || !pState.runner?.set || $("btn-ex-chat-send").disabled) return;
  if (!practiceLater) chatInp.value = "";
  const epoch = pState.chatEpoch;
  const slotIdx = pState.runner.set.current_idx;
  const draft = activeInputEl()?.value || "";
  if (!practiceLater) appendChatMsg("user", msg);
  $("chat-practice").disabled = $("btn-ex-chat-send").disabled = true;
  $("chat-plan").textContent = practiceLater ? "Scheduling…" : "Thinking…";
  try {
    const res = await apiFetch("/api/practice/chat", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        slot_index: slotIdx,
        message: practiceLater ? "" : msg,
        practice_later: practiceLater,
        adapt: $("chat-adapt").checked,
        set_id: pState.runner.set.set_id,
        presentation_id: pState.runner.presentation_id,
        current_draft: draft,
        history: pState.chatHistory.slice(-6),
      }),
    });
    if (!res.ok) {
      if (pState.chatEpoch === epoch) appendChatMsg("assistant", "Help chat is unavailable right now — you can still use Hint and Help.");
      return;
    }
    const data = await res.json();
    if (pState.chatEpoch !== epoch || data.stale_ignored) return;
    if (data.available && !practiceLater) pState.chatHistory.push({role:"user", text:msg},{ role: "assistant", text: data.reply || "" });
    appendChatMsg("assistant", data.reply || "");
    $("chat-plan").textContent = data.review_topic
      ? `${data.review_topic} · ${data.review_added ? "One check later in this set. " : ""}I'll check again after a day without practice. An unaided pass ends extra reviews.`
      : "";
    if (data.set && data.set.set_id === pState.runner?.set.set_id && data.set.current_idx === slotIdx &&
        data.set.slots[slotIdx].attempts_on_slot === pState.runner.set.slots[slotIdx].attempts_on_slot) {
      pState.runner.set = data.set;
      $("runner-step-label").textContent = `${slotIdx+1} / ${data.set.slots.length}`;
    }
    if (data.helped || data.used_chat_target_reveal) observeHelp("chat");
    if (data.helped) {
      pState.assistance.used_hint_or_example = true;
      updateAssistBadge();
    }
    if (data.used_chat_target_reveal) {
      pState.assistance.used_chat_target_reveal = true;
      updateAssistBadge();
    }
  } catch (_) {
    if (pState.chatEpoch === epoch) {
      appendChatMsg("assistant", "Help chat is unavailable right now — you can still use Hint and Help.");
    }
  } finally {
    if (pState.chatEpoch === epoch) {
      $("chat-practice").disabled = $("btn-ex-chat-send").disabled = false;
      if (["Thinking…","Scheduling…"].includes($("chat-plan").textContent)) $("chat-plan").textContent = "";
    }
  }
}

$("btn-ex-chat-toggle").addEventListener("click", () => {
  const drawer = $("ex-chat-drawer");
  const opening = drawer.style.display === "none";
  if (opening) {
    const inp = activeInputEl();
    pState.savedCaret = inp ? { start: inp.selectionStart, end: inp.selectionEnd } : null;
    drawer.style.display = "block";
    pState.chatOpen = true;
    $("ex-chat-input").focus();
  } else {
    drawer.style.display = "none";
    pState.chatOpen = false;
    const inp = activeInputEl();
    if (inp) {
      inp.focus();
      if (pState.savedCaret && pState.savedCaret.start != null) {
        try { inp.setSelectionRange(pState.savedCaret.start, pState.savedCaret.end); } catch (_) {}
      }
    }
  }
});
$("btn-ex-chat-close").addEventListener("click", () => {
  $("ex-chat-drawer").style.display = "none";
  pState.chatOpen = false;
  const inp = activeInputEl();
  if (inp) {
    inp.focus();
    if (pState.savedCaret && pState.savedCaret.start != null) {
      try { inp.setSelectionRange(pState.savedCaret.start, pState.savedCaret.end); } catch (_) {}
    }
  }
});
$("btn-ex-chat-send").addEventListener("click", () => sendPracticeChat());
$("ex-chat-input").addEventListener("keydown", (e) => {
  if (e.key === "Enter") {
    e.preventDefault();
    e.stopPropagation();
    sendPracticeChat();
  }
});

// French accent bar inserts at caret & returns focus immediately.
// Shift-click (or the Aa toggle) inserts uppercase accented letters.
function bindAccentBar(bar, getInput) {
  const toggle = bar.querySelector(".accent-case");
  let upper = toggle?.getAttribute("aria-pressed") === "true";
  const applyCase = () => {
    for (const btn of bar.querySelectorAll(".accent-btn[data-ch]")) {
      const ch = btn.dataset.ch;
      const shown = upper ? ch.toUpperCase() : ch;
      btn.textContent = shown;
      btn.setAttribute("aria-label", shown);
    }
    if (toggle) {
      toggle.setAttribute("aria-pressed", String(upper));
      toggle.classList.toggle("active", upper);
    }
  };
  applyCase();
  if (toggle) toggle.addEventListener("click", e => {
    e.preventDefault();
    upper = !upper;
    applyCase();
    getInput()?.focus();
  });
  bar.addEventListener("click", e => {
    const btn = e.target.closest(".accent-btn[data-ch]");
    if (!btn) return;
    const inp = getInput();
    if (!inp || inp.readOnly) return;
    const raw = btn.dataset.ch;
    const ch = e.shiftKey || upper ? raw.toUpperCase() : raw;
    const start = inp.selectionStart ?? inp.value.length;
    const end = inp.selectionEnd ?? inp.value.length;
    inp.value = inp.value.slice(0, start) + ch + inp.value.slice(end);
    inp.focus();
    inp.setSelectionRange(start + ch.length, start + ch.length);
    inp.dispatchEvent(new Event("input", {bubbles:true}));
  });
}
const practiceAccents = document.querySelector("#runner-exercise-stage .accent-bar");
bindAccentBar(practiceAccents, practiceTypingTarget);

// Enter-key flow for effortless 50-rep keyboard practice
[$("ex-text-input"), $("ex-textarea-input")].forEach((el) => {
  el.addEventListener("keydown", (e) => {
    if (e.altKey && !e.ctrlKey && !e.metaKey && e.code === "KeyH" && $("btn-ex-hint").offsetWidth) {
      e.preventDefault();
      if (!e.repeat) $("btn-ex-hint").click();
      return;
    }
    if (e.key === "Enter" && !e.shiftKey) {
      e.preventDefault();
      if (pState.awaitingSelfCheck) return;
      if (pState.partBuild || pState.rewrite) {
        submitCheck(null);
        return;
      }
      const partCue = $("part-cue");
      if (e.target === activeInputEl() && e.target.value === pState.lastCheckedInput &&
          partCue && $("ex-feedback-box").contains(partCue)) {
        const nextPart = $("rehearse-parts");
        if (nextPart?.advance) {
          nextPart.advance(false);
          return;
        }
        const retry = $("retry-memory");
        if (retry) {
          retry.click();
          return;
        }
      }
      submitCheck(null);
    }
  });
});

window.addEventListener("keydown", (e) => {
  if (e.defaultPrevented || document.querySelector("dialog[open]")) return;
  if (!$("view-practice").classList.contains("active")) return;
  if (!loginOverlay.classList.contains("hidden")) return;
  if (e.key === "Escape" && !e.ctrlKey && !e.metaKey && !e.altKey) {
    if (pState.chatOpen) {
      e.preventDefault();
      $("btn-ex-chat-close").click();
      return;
    }
    if (replayCurrentPracticeAudio()) {
      e.preventDefault();
      return;
    }
  }
  if (
    !e.ctrlKey &&
    !e.metaKey &&
    !e.altKey &&
    (e.key === "r" || e.key === "R") &&
    !["INPUT", "TEXTAREA", "SELECT"].includes(document.activeElement?.tagName)
  ) {
    if (replayCurrentPracticeAudio()) {
      e.preventDefault();
      return;
    }
  }
  if (e.altKey && (e.key === "l" || e.key === "L")) {
    e.preventDefault();
    replayCurrentPracticeAudio();
    return;
  }
  const activeEl = document.activeElement;
  const interactiveFocus = Boolean(
    activeEl &&
      (["INPUT", "TEXTAREA", "SELECT", "BUTTON", "A"].includes(activeEl.tagName) ||
        activeEl.closest("button, a, [role='button']"))
  );
  if (e.key === "Enter" && !interactiveFocus && activeEl?.tagName !== "SUMMARY") {
    if ($("practice-home-card").style.display !== "none") {
      e.preventDefault();
      $("btn-practice-continue").click();
    } else if ($("runner-learn-card").style.display !== "none" && $("runner-exercise-stage").style.display === "none") {
      e.preventDefault();
      ($("guided-lesson").querySelector(".recall-pair .primary") ||
        ($("learn-workbook").hidden || $("btn-start-after-learn").classList.contains("primary")
          ? $("btn-start-after-learn") : $("learn-workbook"))).click();
    } else if (pState.awaitingAdvance || pState.pendingRewrite || pState.pendingPartBuild || pState.partBuild) {
      e.preventDefault();
      submitCheck();
    } else if ($("practice-summary-card").style.display !== "none") {
      e.preventDefault();
      $("btn-sum-next").click();
    }
  }
  // Quick 1-4 choice shortcuts ONLY when choices are exposed and focus is NOT inside a text input/textarea
  if (
    pState.choicesVisible &&
    $("ex-choices-row").style.display !== "none" &&
    !pState.rewrite && !pState.partBuild &&
    ["1", "2", "3", "4"].includes(e.key) &&
    !["INPUT", "TEXTAREA", "SELECT"].includes(document.activeElement?.tagName)
  ) {
    const inp = activeInputEl();
    if (inp.value === "" && !pState.awaitingAdvance) {
      const idx = Number(e.key) - 1;
      const btns = $("ex-choices-row").querySelectorAll(".choice-btn");
      if (btns[idx]) {
        e.preventDefault();
        btns[idx].click();
      }
    }
  }
});


// --- Active Podcast Listening Drill Controller ---
const pDrillState = { current: null, seen: [], checked: false, rate: 1.0, inFlight: null, generation: 0, chatUsed: false, feed: null };

// Snapshot the item at open time. Keep signed URLs, drafts and recordings out of notes.
function noteContext() {
  const surface = document.querySelector(".view-section.active").id;
  const ctx = { surface };
  let media, path;
  if (surface === "view-practice" && $("practice-runner-card").getClientRects().length) {
    const { set, exercise, skill } = pState.runner;
    ctx.set_id = set.set_id;
    ctx.skill_id = skill.id;
    media = practiceAudioEl;
    path = media.dataset.assetUrl;
    if ($("runner-exercise-stage").getClientRects().length) {
      ctx.exercise_id = exercise.id;
      path ||= exercise.prompt_audio?.url;
    }
  } else if (surface === "view-listen") {
    ctx.surface += "/" + immState.sub;
    if (immState.sub === "pod-drill") {
      ctx.clip_id = pDrillState.current?.clip_id;
      media = $("pdrill-audio");
    } else if (["podcasts", "sofad-audio"].includes(immState.sub)) {
      ctx.clip_id = immState.activeClip?.id;
      media = $("imm-audio");
    }
    if (ctx.clip_id) path = media.getAttribute("src");
  } else if (surface === "view-tools") {
    ctx.surface += "/" + (document.querySelector("#view-tools details[open]")?.id || "default");
  }
  if (path) {
    ctx.audio_path = new URL(path, location.href).pathname;
    ctx.position_ms = Math.round(media.currentTime * 1000);
  }
  return ctx;
}

const noteDialog = $("note-dialog");
let noteSnapshot, noteTimer;
let screenshot = null, imageVersion = 0;
function feedbackDraftKey(snapshot = noteSnapshot) {
  const s = snapshot || {};
  return "feedback-draft:" + JSON.stringify([
    s.surface || "", s.set_id || "", s.skill_id || "",
    s.exercise_id || "", s.clip_id || "",
  ]);
}
function saveFeedbackDraft() {
  if (!noteSnapshot) return;
  const key = feedbackDraftKey();
  const text = $("note-text").value;
  if (text.trim()) {
    try {
      sessionStorage.setItem(key, JSON.stringify({
        text,
        category: $("note-category").value,
      }));
    } catch (_) {}
  } else {
    try { sessionStorage.removeItem(key); } catch (_) {}
  }
}
function clearFeedbackDraft(snapshot = noteSnapshot) {
  try { sessionStorage.removeItem(feedbackDraftKey(snapshot)); } catch (_) {}
}
function loadFeedbackDraft() {
  try {
    const raw = sessionStorage.getItem(feedbackDraftKey());
    if (!raw) return null;
    const draft = JSON.parse(raw);
    return draft && typeof draft.text === "string" ? draft : null;
  } catch (_) {
    return null;
  }
}
function clearScreenshot() {
  imageVersion++;
  if (screenshot) URL.revokeObjectURL($("note-preview").src);
  screenshot = null;
  $("note-preview").removeAttribute("src");
  $("note-image").hidden = true;
  $("note-file").value = "";
  $("note-send").disabled = false;
}
async function attachScreenshot(file) {
  if (!file || $("note-send").disabled) return;
  const version = ++imageVersion;
  $("note-send").disabled = true;
  $("note-error").textContent = "";
  try {
    if (!["image/png","image/jpeg","image/webp"].includes(file.type) || file.size > 20*1024*1024) throw new Error();
    const image = await createImageBitmap(file);
    const scale = Math.min(1, 2400 / Math.max(image.width, image.height));
    const canvas = document.createElement("canvas");
    canvas.width = Math.max(1, Math.round(image.width * scale));
    canvas.height = Math.max(1, Math.round(image.height * scale));
    const ctx = canvas.getContext("2d");
    ctx.fillStyle = "white";
    ctx.fillRect(0, 0, canvas.width, canvas.height);
    ctx.drawImage(image, 0, 0, canvas.width, canvas.height);
    image.close();
    const blob = await new Promise(resolve => canvas.toBlob(resolve, "image/jpeg", 0.88));
    if (version !== imageVersion) return;
    if (!blob || blob.size > 2*1024*1024) throw new Error();
    clearScreenshot();
    screenshot = blob;
    $("note-preview").src = URL.createObjectURL(blob);
    $("note-image").hidden = false;
  } catch {
    if (version === imageVersion) $("note-error").textContent = uiLang === "fr"
      ? "Image non jointe. Essayez une capture plus petite (PNG, JPEG ou WebP)."
      : "Image not attached. Try a smaller PNG, JPEG or WebP screenshot.";
  } finally {
    if (version === imageVersion) $("note-send").disabled = false;
  }
}
$("note-remove").onclick = () => { if (!$("note-send").disabled) clearScreenshot(); };
$("note-attach").onclick = () => $("note-file").click();
$("note-file").onchange = e => attachScreenshot(e.target.files[0]);
noteDialog.addEventListener("close", () => {
  resumeAttempt();
  saveFeedbackDraft();
  clearScreenshot();
});
$("note-text").addEventListener("input", saveFeedbackDraft);
$("note-category").addEventListener("change", saveFeedbackDraft);
noteDialog.addEventListener("paste", e => {
  const file = Array.from(e.clipboardData?.files || []).find(f => f.type.startsWith("image/"));
  if (file) { e.preventDefault(); attachScreenshot(file); }
});
noteDialog.addEventListener("keydown", e => e.stopPropagation());
noteDialog.addEventListener("cancel", e => { if ($("note-send").disabled) e.preventDefault(); });
$("note-cancel").onclick = () => noteDialog.close();
function openFeedbackDialog() {
  noteSnapshot = noteContext();
  const { exercise_id, clip_id, audio_path, position_ms } = noteSnapshot;
  const viewLabels = { "view-practice": "Home", "view-listen": "Listen & Read", "view-sequence": "Learning path", "view-tools": "Progress & tools" };
  const view = viewLabels[document.querySelector(".view-section.active")?.id] || "Home";
  $("note-context").textContent = [view, exercise_id || clip_id,
    audio_path && `${audio_path.split("/").pop()} · ${(position_ms / 1000).toFixed(1)} s`]
    .filter(Boolean).join(" · ");
  $("note-form").reset();
  $("note-error").textContent = "";
  const guidedVisible = $("guided-lesson") && !$("guided-lesson").hidden &&
    $("runner-learn-card")?.style.display !== "none";
  $("note-category").value = audio_path ? "audio" : (exercise_id || guidedVisible) ? "content" : "interface";
  const draft = loadFeedbackDraft();
  if (draft) {
    $("note-text").value = draft.text;
    if (draft.category) $("note-category").value = draft.category;
  }
  pauseAttempt();
  noteDialog.showModal();
}
document.querySelectorAll("[data-note]").forEach(btn => btn.onclick = openFeedbackDialog);
$("note-form").onsubmit = async e => {
  e.preventDefault();
  const comment = $("note-text").value.trim();
  const fr = uiLang === "fr";
  if ($("note-send").disabled) return;
  if (!comment && !screenshot) {
    $("note-error").textContent = fr ? "Ajoutez un commentaire ou une capture." : "Add a comment or screenshot.";
    return;
  }
  $("note-send").disabled = $("note-cancel").disabled = true;
  try {
    const note = JSON.stringify({ ...noteSnapshot, category: $("note-category").value, comment });
    const request = { method: "POST", body: note };
    if (screenshot) {
      request.body = new FormData();
      request.body.append("note", note);
      request.body.append("screenshot", screenshot, "screenshot.jpg");
    } else request.headers = { "Content-Type": "application/json" };
    const res = await apiFetch("/api/feedback", request);
    if (!res.ok) throw new Error();
    clearFeedbackDraft();
    $("note-text").value = "";
    $("note-form").reset();
    noteDialog.close();
    $("note-saved").textContent = fr ? "Commentaire enregistré" : "Feedback saved";
    clearTimeout(noteTimer);
    noteTimer = setTimeout(() => $("note-saved").textContent = "", 2400);
    if (noteSnapshot.exercise_id) activeInputEl().focus();
  } catch {
    $("note-error").textContent = fr ? "Échec de l’enregistrement. Réessayez." : "Couldn’t save. Try again.";
  } finally {
    $("note-send").disabled = $("note-cancel").disabled = false;
  }
};

const askDialog = $("ask-dialog");
let askState = null;
function appendAskMessage(role, text) {
  const div = document.createElement("div");
  div.className = `ask-msg ${role}`;
  div.innerHTML = role === "user" ? `<strong>You:</strong> ${escapeHtml(text)}` : escapeHtml(text);
  $("ask-messages").appendChild(div);
  $("ask-messages").scrollTop = $("ask-messages").scrollHeight;
}
function askContextForView() {
  if ($("view-listen").classList.contains("active")) {
    if (immState.sub === "pod-drill" && pDrillState.current) {
      const d = pDrillState.current;
      return {
        surface: "podcast_drill",
        label: `Listening practice · ${d.source_title || "Balado"}`,
        context: `Écoute active d'un extrait de balado (${d.dialect || "fr-QC"}).\nTitre : ${d.source_title || ""}\nPhrase à trous : ${d.before || ""} ___ ${d.after || ""}\n${d.hint ? `Indice : ${d.hint}\n` : ""}Le mot manquant a ${d.target_len || "?"} lettres. Donne un indice sans écrire le mot manquant.`,
      };
    }
    if (immState.sub === "reader") {
      const title = document.querySelector("#reader-list h2")?.textContent?.trim() || "Lecture";
      const body = document.querySelector("#reader-list .reading-body")?.textContent || "";
      return { surface: "reader", label: title, context: `Lecture : ${title}\n${body.slice(0, 1400)}` };
    }
  }
  if ($("view-practice").classList.contains("active") && pState.runner?.skill) {
    const sk = pState.runner.skill;
    const guided = $("guided-lesson");
    if ($("runner-learn-card")?.style.display !== "none" && guided && !guided.hidden) {
      const recallWord = guided.querySelector(".recall-word")?.textContent?.trim();
      if (recallWord) {
        return {
          surface: "guided_plural",
          label: `Pluriel des noms · ${sk.title}`,
          context: `Autoévaluation du pluriel en français.\nMot singulier : « ${recallWord} »\nConsigne : dire ou écrire le pluriel avec son article.\nCompétence : ${sk.title}\nRègle : ${sk.one_sentence_rule}\nExplique la règle ou donne un indice sans écrire directement la forme au pluriel.`,
        };
      }
      return {
        surface: "guided_lesson",
        label: sk.title,
        context: `Leçon guidée : ${sk.title}\nRègle : ${sk.one_sentence_rule}\n${(guided.textContent || "").trim().slice(0, 1200)}`,
      };
    }
    return {
      surface: "practice_lesson",
      label: sk.title,
      context: `Compétence : ${sk.title}\nRègle : ${sk.one_sentence_rule}\nExemples : ${(sk.contrasting_examples || []).map(x => x.french).join(" | ")}\nAide : ${(sk.help_bullets || []).join(" ")}`,
    };
  }
  return {
    surface: "page",
    label: "Français du Québec",
    context: (document.querySelector(".view-section.active")?.innerText || "").slice(0, 1200),
  };
}
function openAskDialog(ctx = askContextForView()) {
  askState = { ...ctx, history: [] };
  $("ask-context").textContent = ctx.label || "";
  $("ask-messages").replaceChildren();
  $("ask-input").value = "";
  $("ask-status").textContent = "";
  $("ask-send").disabled = false;
  if (!askDialog.open) askDialog.showModal();
  setTimeout(() => $("ask-input").focus(), 20);
}
async function sendAskMessage() {
  const question = $("ask-input").value.trim();
  if (!question || !askState || $("ask-send").disabled) return;
  const state = askState;
  $("ask-input").value = "";
  appendAskMessage("user", question);
  $("ask-send").disabled = true;
  $("ask-status").textContent = "Thinking…";
  try {
    const res = await apiFetch("/api/help/chat", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        surface: state.surface,
        context: state.context,
        question,
        history: state.history.slice(-6),
      }),
    });
    const data = res.ok ? await res.json() : null;
    if (state !== askState) return;
    const reply = data?.reply?.trim();
    if (!data?.available || !reply) {
      appendAskMessage("assistant", reply || "Help chat is unavailable right now — you can still use Hint and the lesson.");
      return;
    }
    appendAskMessage("assistant", reply);
    state.history.push({ role: "user", text: question }, { role: "assistant", text: reply });
    if (state.surface === "podcast_drill") pDrillState.chatUsed = true;
  } catch (_) {
    if (state === askState) appendAskMessage("assistant", "Help chat is unavailable right now — you can still use Hint and the lesson.");
  } finally {
    if (state === askState) {
      $("ask-send").disabled = false;
      $("ask-status").textContent = "";
      $("ask-input").focus();
    }
  }
}
$("ask-close").onclick = () => askDialog.close();
askDialog.addEventListener("cancel", () => { askState = null; });
askDialog.addEventListener("close", () => { askState = null; });
askDialog.addEventListener("keydown", e => e.stopPropagation());
$("ask-send").onclick = sendAskMessage;
$("ask-input").addEventListener("keydown", e => {
  if (e.key === "Enter") {
    e.preventDefault();
    e.stopPropagation();
    sendAskMessage();
  }
});
if ($("btn-learn-ask")) $("btn-learn-ask").onclick = () => openAskDialog(askContextForView());

const drillAudio = $("pdrill-audio");
const drillAuto = $("pdrill-autoplay");
const drillBoost = $("pdrill-boost");
drillAuto.checked = localStorage.getItem("podcast-autoplay") !== "off";
drillAuto.onchange = () => localStorage.setItem("podcast-autoplay", drillAuto.checked ? "on" : "off");
drillBoost.checked = localStorage.getItem("podcast-boost") !== "off";
drillAudio.volume = 1;
let drillAudioCtx = null, drillGain = null;
function applyDrillGain() {
  if (drillGain) drillGain.gain.value = drillBoost.checked ? 1.6 : 1.0;
}
async function ensureDrillGain() {
  if (drillGain) {
    if (drillAudioCtx?.state === "suspended") await drillAudioCtx.resume().catch(() => {});
    applyDrillGain();
    return;
  }
  const Ctx = window.AudioContext || window.webkitAudioContext;
  if (!Ctx) return;
  try {
    const ctx = new Ctx();
    if (ctx.state === "suspended") {
      await Promise.race([
        ctx.resume(),
        new Promise(resolve => setTimeout(resolve, 150)),
      ]);
    }
    if (ctx.state !== "running") {
      await ctx.close().catch(() => {});
      return;
    }
    const src = ctx.createMediaElementSource(drillAudio);
    const gain = ctx.createGain();
    const comp = ctx.createDynamicsCompressor();
    comp.threshold.value = -18;
    comp.knee.value = 12;
    comp.ratio.value = 4;
    comp.attack.value = 0.003;
    comp.release.value = 0.25;
    src.connect(gain);
    gain.connect(comp);
    comp.connect(ctx.destination);
    drillAudioCtx = ctx;
    drillGain = gain;
    applyDrillGain();
  } catch (_) {}
}
drillBoost.onchange = () => {
  localStorage.setItem("podcast-boost", drillBoost.checked ? "on" : "off");
  if (drillBoost.checked) ensureDrillGain().then(applyDrillGain);
  else applyDrillGain();
};
const drillVisible = () => immState.sub === "pod-drill" && $("view-listen").classList.contains("active")
  && !document.hidden && !noteDialog.open && loginOverlay.classList.contains("hidden");

function setDrillRange(range, loop) {
  pDrillState.range = range;
  pDrillState.loop = loop;
  drillAudio.loop = loop && !range;
  $("btn-pdrill-loop").textContent = !range ? "Loop clip" : range === pDrillState.blank ? "Loop blank" : "Loop word";
  $("btn-pdrill-loop").setAttribute("aria-pressed", String(loop));
}

async function playDrillAt(start, range = null) {
  if (!drillVisible() || !pDrillState.current) return;
  const generation = pDrillState.generation;
  setDrillRange(range, pDrillState.loop);
  $("pdrill-status").textContent = "";
  try {
    if (drillAudio.error) drillAudio.load();
    if (drillBoost.checked) await ensureDrillGain();
    drillAudio.currentTime = start;
    drillAudio.playbackRate = pDrillState.rate;
    await drillAudio.play();
  } catch (err) {
    if (generation !== pDrillState.generation || err.name === "AbortError") return;
    $("pdrill-status").textContent = err.name === "NotAllowedError"
      ? "Autoplay blocked. Press Replay all to start." : "Audio unavailable. Try Replay all or report this clip.";
  }
}
function updateDrillTiming() {
  const d = pDrillState.current;
  const duration = drillAudio.duration;
  if (!d || !Number.isFinite(duration) || duration <= 0) return;
  $("pdrill-meta").textContent = `${Math.round(d.wpm || 0)} WPM · ${duration.toFixed(1)}s`;
  const [a,b] = d.target_ms || [];
  const valid = a >= 0 && b > a && b <= duration * 1000 + 100;
  pDrillState.blank = valid ? [Math.max(0, a/1000 - 0.9), Math.min(duration, b/1000 + 0.9)] : null;
  $("btn-pdrill-blank").hidden = !valid;
}
drillAudio.addEventListener("durationchange", updateDrillTiming);
drillAudio.addEventListener("play", () => {
  if (!drillVisible()) drillAudio.pause();
  else $("pdrill-status").textContent = "";
});
drillAudio.addEventListener("timeupdate", () => {
  const range = pDrillState.range;
  if (!range || drillAudio.seeking || drillAudio.paused || drillAudio.currentTime < range[1]) return;
  if (pDrillState.loop) drillAudio.currentTime = range[0];
  else {
    drillAudio.pause();
    if (range !== pDrillState.blank) setDrillRange(null,false);
  }
});
drillAudio.addEventListener("ended", () => {
  if (pDrillState.loop && pDrillState.range) playDrillAt(pDrillState.range[0], pDrillState.range);
});
drillAudio.addEventListener("seeking", () => {
  const r = pDrillState.range;
  if (r && (drillAudio.currentTime < r[0] - 0.05 || drillAudio.currentTime > r[1])) setDrillRange(null, false);
});
document.addEventListener("visibilitychange", () => { if (document.hidden) drillAudio.pause(); });

async function loadNextPodcastDrill() {
  closeGlossaryPopover();
  const generation = ++pDrillState.generation;
  pDrillState.inFlight = null;
  $("btn-pdrill-next").disabled = false;
  const path = pDrillState.path;
  const clipId = path?.drill?.clip_id || path?.clip_id;
  // A topic match can belong to a different objective. The server binds
  // this encounter to the clip's actual skill when presenting it.
  const selection = path ? { clip_id: clipId } : {
    exclude: pDrillState.seen.slice(-25),
    ...(pDrillState.feed ? { feed: pDrillState.feed } : {}),
  };
  setDrillRange(null, false);
  pDrillState.blank = null;
  $("btn-pdrill-blank").hidden = true;
  $("pdrill-status").textContent = "";
  $("pdrill-meta").textContent = "";
  pDrillState.current = null;
  $("pdrill-audio").pause();
  $("pdrill-audio").removeAttribute("src");
  $("pdrill-audio").load();
  $("pdrill-title").textContent = "Loading";
  $("pdrill-sentence").textContent = "";
  pDrillState.checked = false;
  pDrillState.chatUsed = false;
  $("pdrill-feedback").style.display = "none";
  invalidateComprehensionQuestions($("pdrill-comprehension"));
  $("pdrill-comprehension").hidden = true;
  $("pdrill-comprehension").replaceChildren();
  $("pdrill-hint-box").style.display = "none";
  $("btn-pdrill-hint").hidden = false;
  $("btn-pdrill-hint").textContent = "Hint";
  $("btn-pdrill-next").hidden = false;
  $("btn-pdrill-next").textContent = path ? (uiLang === "fr" ? "Passer" : "Skip") : "Next clip →";
  pDrillState.hints = 0;
  $("pdrill-input").readOnly = false;
  $("pdrill-input").value = "";
  $("btn-pdrill-check").textContent = "Check";
  if (path && !clipId) {
    $("pdrill-title").textContent = "Couldn’t load clip.";
    return;
  }
  let data;
  try {
    const res = await apiFetch("/api/podcasts/drill/present", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(selection),
    });
    if (generation !== pDrillState.generation) return;
    if (!res.ok) throw new Error();
    data = await res.json();
  } catch (_) {
    if (generation === pDrillState.generation) $("pdrill-title").textContent = "Couldn’t load clip.";
    return;
  }
  if (generation !== pDrillState.generation) return;
  pDrillState.current = data.drill ? {
    ...data.drill,
    skill_id: data.skill_id,
    encounter_id: data.encounter_id,
    presented_at: data.presented_at,
  } : null;
  if (!pDrillState.current) {
    $("pdrill-title").textContent = "No podcast clips available for drilling yet.";
    $("pdrill-sentence").textContent = "";
    return;
  }
  const d = pDrillState.current;
  if (!path) pDrillState.feed = d.feed_name || d.source_title || pDrillState.feed;
  if (path) {
    localStorage.setItem("podcast:resumeAfter", String(Date.now()+86400000));
    startedDecision();
  }
  $("pdrill-eyebrow").textContent = d.feed_name?.trim().toLowerCase() === d.source_title?.trim().toLowerCase() ? "" : d.feed_name;
  $("pdrill-title").textContent = d.source_title;
  $("pdrill-meta").textContent = `${Math.round(d.wpm || 0)} WPM`;
  const aud = $("pdrill-audio");
  aud.src = d.audio_url;
  aud.playbackRate = pDrillState.rate;
  const gOpts = { sourceRef: d.source_title, clipId: d.clip_id, times:d.word_ms || [],
    context:`${d.before}___${d.after}` };
  const offset = (d.before.match(/\s+/g) || []).length;
  $("pdrill-sentence").innerHTML = `${glossifyText(d.before, gOpts)}<span class="blank-pill">___</span>${glossifyText(d.after, {...gOpts, offset})}`;
  if (drillVisible()) {
    $("pdrill-input").focus();
    if (drillAuto.checked) playDrillAt(0);
  }
}

async function checkPodcastDrill() {
  const generation = pDrillState.generation;
  if (pDrillState.inFlight === generation || !pDrillState.current) return;
  if (pDrillState.checked) {
    if (pDrillState.path) return returnToPractice();
    pDrillState.seen.push(pDrillState.current.clip_id);
    await loadNextPodcastDrill();
    return;
  }
  const txt = $("pdrill-input").value.trim();
  if (!txt) return;
  pDrillState.inFlight = generation;
  $("btn-pdrill-next").disabled = true;
  try {
    const res = await apiFetch("/api/podcasts/drill/check", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ clip_id: pDrillState.current.clip_id, response_text: txt,
        encounter_id: pDrillState.current.encounter_id,
        path_skill:pDrillState.path ? pDrillState.current.skill_id : undefined, path_reason:pDrillState.path?.reason,
        used_hint: pDrillState.hints > 0 || pDrillState.chatUsed }),
    });
    if (!res.ok) throw new Error();
    const data = await res.json();
    if (generation !== pDrillState.generation || data.clip_id !== pDrillState.current?.clip_id) return;
    const g = data.grade || {};
    if (pDrillState.path) endDecision(true);
    pDrillState.checked = true;
    $("btn-pdrill-check").textContent = pDrillState.path ? uiT("continue", "Continue") : "Next clip (Enter)";
    $("btn-pdrill-next").hidden = true;
    $("btn-pdrill-hint").hidden = true;
    $("pdrill-hint-box").style.display = "none";
    $("pdrill-input").readOnly = true;
    const fb = $("pdrill-feedback");
    fb.style.display = "block";
    fb.className = `feedback-box ${g.passed ? "ok" : "err"}`;
    const d = pDrillState.current;
    const trHtml = glossifyText(data.full_transcript || "", {
      times:d.word_ms || [],
      sourceRef: `${d.feed_name} — ${d.source_title}`,
      clipId: d.clip_id,
      context: data.full_transcript || "",
    });
    fb.innerHTML = `<div style="font-weight:700;">${g.passed ? "Correct." : (uiLang === "fr" ? "Pas tout à fait." : "Not quite.")} <strong lang="fr">${escapeHtml(data.target_word || "")}</strong></div>
      <div style="margin-top:0.45rem;padding:0.55rem 0.7rem;background:#fffdf7;border:1px solid var(--border);border-radius:8px;line-height:1.55;">${trHtml}</div>
      <div style="margin-top:0.45rem;display:flex;gap:0.45rem;align-items:center;">
        <button type="button" id="btn-pdrill-save-phrase" class="btn" style="padding:0.25rem 0.65rem;font-size:0.78rem;background:#eaf1e4;border-color:#b7c9ad;color:#2f5d43;">Enregistrer dans mes phrases (FSRS)</button>
        <span id="pdrill-save-status" style="font-size:0.76rem;color:#2f5d43;"></span>
      </div>`;
    const saveBtn = $("btn-pdrill-save-phrase");
    if (saveBtn) {
      saveBtn.addEventListener("click", async () => {
        const sRes = await apiFetch("/api/missed-phrases", {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({
            french_phrase: (data.full_transcript || "").slice(0, 260),
            english_gloss: `Écoute active (${d.dialect}, mot : ${data.target_word || ""})`,
            qc_level: $("band-select")?.value || "qc3",
            source_ref: `${d.feed_name} — ${d.source_title}`,
            audio_clip_ref: d.clip_id,
          }),
        });
        $("pdrill-save-status").textContent = sRes.ok ? "Enregistré !" : "Erreur";
      });
    }
    if (data.recall && !pDrillState.path) {
      const handoff = document.createElement("div");
      handoff.className = "feedback-actions";
      const recallBtn = document.createElement("button");
      recallBtn.type = "button";
      recallBtn.id = "btn-pdrill-recall";
      recallBtn.className = "btn";
      recallBtn.textContent = uiT("recall_clip_title", "Now recall one word from this clip");
      recallBtn.onclick = () => openContentRecall(data.recall, {
        title: recallBtn.textContent,
        item: { source_type: "podcast_clip", source_ref: `${d.feed_name} — ${d.source_title}` },
      });
      handoff.appendChild(recallBtn);
      fb.appendChild(handoff);
    }
    if (!pDrillState.path) loadComprehensionQuestions(d.clip_id, $("pdrill-comprehension"));
  } catch {
    if (generation === pDrillState.generation) {
      $("pdrill-feedback").textContent = "Couldn’t save your answer. Please retry.";
      $("pdrill-feedback").style.display = "block";
    }
  } finally {
    if (generation === pDrillState.generation) {
      $("btn-pdrill-next").disabled = false;
      if (pDrillState.inFlight === generation) pDrillState.inFlight = null;
    }
  }
}

$("btn-pdrill-check").addEventListener("click", checkPodcastDrill);
$("btn-pdrill-ask").addEventListener("click", () => openAskDialog(askContextForView()));
$("pdrill-input").addEventListener("keydown", (e) => {
  if (e.key === "Enter") { e.preventDefault(); checkPodcastDrill(); }
});
$("btn-pdrill-hint").addEventListener("click", () => {
  const d = pDrillState.current;
  if (!d?.hint || pDrillState.checked || pDrillState.inFlight === pDrillState.generation) return;
  const fr = uiLang === "fr";
  const left = d.before.match(GLOSS_WORD_RE)?.slice(-2).join(" ");
  const right = d.after.match(GLOSS_WORD_RE)?.slice(0,2).join(" ");
  const context = left && right ? (fr ? `Écoute entre « ${left} » et « ${right} ».`
    : `Listen between « ${left} » and « ${right} ».`)
    : (fr ? "Répète la phrase à voix haute." : "Repeat the phrase aloud.");
  const first = d.meaning_cue?.[fr ? 1 : 0] || context;
  const cues = [...new Set([first,context,d.hint])];
  const next = pDrillState.hints++;
  $("pdrill-hint-box").textContent = cues[next];
  $("btn-pdrill-hint").textContent = fr ? "Autre indice" : "Another clue";
  $("btn-pdrill-hint").hidden = next + 1 >= cues.length;
  if (cues[next] === context && pDrillState.blank) playDrillAt(pDrillState.blank[0],pDrillState.blank);
  $("pdrill-hint-box").style.display = "block";
  $("pdrill-input").focus();
});
$("btn-pdrill-next").addEventListener("click", async () => {
  if (pDrillState.path) return returnToPractice();
  if (pDrillState.current) pDrillState.seen.push(pDrillState.current.clip_id);
  await loadNextPodcastDrill();
});
$("btn-pdrill-replay").addEventListener("click", () => {
  playDrillAt(0);
  $("pdrill-input").focus();
});
$("btn-pdrill-back").onclick = () => {
  playDrillAt(Math.max(0, drillAudio.currentTime - 3));
  $("pdrill-input").focus();
};
$("btn-pdrill-blank").onclick = () => {
  const r = pDrillState.blank;
  if (r) playDrillAt(r[0], r);
  $("pdrill-input").focus();
};
$("btn-pdrill-loop").onclick = () => {
  if (!pDrillState.current) return;
  const r = pDrillState.range;
  setDrillRange(r, !pDrillState.loop);
  if (pDrillState.loop && drillAudio.paused) playDrillAt(r?.[0] || 0, r);
  $("pdrill-input").focus();
};
window.addEventListener("keydown", e => {
  if (document.querySelector("dialog[open]")) return;
  if (!drillVisible() || !pDrillState.current || e.defaultPrevented || e.isComposing ||
      e.ctrlKey || e.altKey || e.metaKey || e.shiftKey || currentGlossState) return;
  const id = {Escape:"replay", F2:"back", F4:"blank"}[e.key];
  if (!id || $("btn-pdrill-" + id).hidden) return;
  e.preventDefault();
  if (!e.repeat) $("btn-pdrill-" + id).click();
});
$("btn-pdrill-speed").addEventListener("click", () => {
  const rates = [0.75, 0.9, 1.0];
  const next = rates[(rates.indexOf(pDrillState.rate) + 1) % rates.length];
  pDrillState.rate = next;
  $("btn-pdrill-speed").textContent = `${next}x`;
  $("pdrill-audio").playbackRate = next;
});

// --- Main-Loop Speaking Studio Controller (Listen & Read -> Speak) ---
let speakCustomPrompt = null;
let speakContext = null;
let completedSkill = null;
let speaking = null;

function finishRecording(session) {
  if (session.elapsed != null) return;
  clearInterval(session.timer);
  session.elapsed = Math.min(session.secs, (performance.now() - session.start) / 1000);
  if (session.recorder?.state === "recording") session.recorder.stop();
  session.stream?.getTracks().forEach(track => track.stop());
}
function cancelMainSpeak() {
  if (speaking) finishRecording(speaking);
  speaking = null;
  $("btn-speak-stop").textContent = "Stop & Save";
  $("btn-speak-stop").disabled = true;
  $("speak-status").textContent = "";
  $("speak-clock").textContent = "60s";
}
window.addEventListener("pagehide", cancelMainSpeak);

function renderSpeakPrompt() {
  const txt = speakCustomPrompt || $("speak-prompt-select").value;
  $("speak-prompt-body").innerHTML = glossifyText(txt, { sourceRef: "Production orale", context: txt });
}
$("speak-prompt-select").addEventListener("change", () => {
  speakCustomPrompt = null;
  speakContext = null;
  renderSpeakPrompt();
});

async function startMainSpeak(secs, round) {
  cancelMainSpeak();
  const session = { start: performance.now(), secs, round, chunks: [], context:speakContext, decision };
  speaking = session;
  $("btn-speak-stop").disabled = false;
  $("speak-clock").textContent = `${secs}s`;
  $("speak-status").textContent = `Chrono lancé (${round})…`;
  session.timer = setInterval(() => {
    const left = secs - Math.floor((performance.now() - session.start) / 1000);
    $("speak-clock").textContent = `${Math.max(0, left)}s`;
    if (left <= 0) {
      finishRecording(session);
      $("speak-status").textContent = "Temps écoulé. Enregistre ta tentative.";
    }
  }, 1000);
  if (navigator.mediaDevices?.getUserMedia && typeof MediaRecorder !== "undefined") {
    try {
      const stream = await navigator.mediaDevices.getUserMedia({ audio: true });
      if (session !== speaking || session.elapsed != null) {
        stream.getTracks().forEach(track => track.stop());
        return;
      }
      session.stream = stream;
      const recorder = session.recorder = new MediaRecorder(stream);
      recorder.ondataavailable = ev => { if (ev.data?.size) session.chunks.push(ev.data); };
      recorder.start();
      session.done = new Promise(resolve => { recorder.onstop = resolve; });
      $("speak-status").textContent = `Enregistrement en cours (${round})…`;
    } catch (_) {
      session.stream?.getTracks().forEach(track => track.stop());
      if (session !== speaking || session.elapsed != null) return;
      $("speak-status").textContent = `Chrono actif (${round}, sans micro).`;
    }
  }
}
$("btn-speak-start-30").addEventListener("click", () => startMainSpeak(30, "30s"));
$("btn-speak-start-60").addEventListener("click", () => startMainSpeak(60, "60s"));
$("btn-speak-start-90").addEventListener("click", () => startMainSpeak(90, "90s"));

async function saveSpeakingAttempt(session) {
  const res = await apiFetch("/api/speaking-attempts", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({
      qc_level: $("band-select")?.value || "qc3",
      sprint_round: session.round,
      duration_secs: session.elapsed,
      self_transcript: $("speak-transcript").value || null,
      hesitation_notes: $("speak-hesitations").value || null,
      rubric: {
        conflict_explained: $("sp-rub-1").checked,
        specific_alternative: $("sp-rub-2").checked,
        followup_answered: $("sp-rub-3").checked,
        plan_confirmed: $("sp-rub-4").checked,
      },
      ...(session.context || {}),
    }),
  });
  if (!res.ok) throw new Error("Speaking attempt not saved");
  return (await res.json()).id;
}

$("btn-speak-stop").addEventListener("click", async () => {
  const session = speaking;
  if (!session) return;
  finishRecording(session);
  $("btn-speak-stop").disabled = true;
  try {
    if (session.done && !session.blob) {
      await session.done;
      if (session !== speaking) return;
      session.blob = new Blob(session.chunks, { type: "audio/webm" });
      const pb = $("speak-playback");
      if (pb.src) URL.revokeObjectURL(pb.src);
      pb.src = URL.createObjectURL(session.blob);
      pb.style.display = "block";
    }
    session.savedId ??= await saveSpeakingAttempt(session);
    if (session.blob?.size && session.savedId) {
      const upload = await apiFetch(`/api/speaking-attempts/${encodeURIComponent(session.savedId)}/audio`, {
        method: "PUT",
        headers: { "Content-Type": "audio/webm" },
        body: session.blob,
      });
      if (!upload.ok) throw new Error("Recording not saved");
    }
  } catch {
    if (session !== speaking) return;
    $("speak-status").textContent = "Impossible d'enregistrer pour l'instant.";
    $("btn-speak-stop").textContent = uiLang === "fr" ? "Réessayer" : "Retry save";
    $("btn-speak-stop").disabled = false;
    return;
  }
  if (session !== speaking) return;
  speaking = null;
  $("speak-status").textContent = "Enregistré dans tes notes orales !";
  $("speak-transcript").value = "";
  $("speak-hesitations").value = "";
  if (session.context && session.decision === decision) await completeContentStep();
  else await loadMainSpeakAttempts();
});

async function loadMainSpeakAttempts() {
  const res = await apiFetch("/api/speaking-attempts");
  if (!res.ok) return;
  const data = await res.json();
  const box = $("speak-recent-list");
  const list = (data.attempts || []).slice(0, 4);
  if (!list.length) {
    box.innerHTML = `<div style="font-size:0.82rem;color:var(--muted);">Aucun enregistrement pour l'instant. Lance un chrono de 30 s ou 60 s ci-dessus.</div>`;
    return;
  }
  box.innerHTML = `<div style="font-size:0.82rem;font-weight:700;margin-bottom:0.4rem;">Derniers essais enregistrés</div>` +
    list.map((a) => {
      const aud = a.audio_r2_key
        ? `<audio controls preload="none" crossorigin="use-credentials" src="/api/speaking-attempts/${encodeURIComponent(a.id)}/audio" style="width:100%;margin-top:0.3rem;"></audio>`
        : "";
      return `<div style="padding:0.55rem 0.7rem;border:1px solid var(--border);border-radius:8px;margin-bottom:0.4rem;background:var(--panel-2);font-size:0.82rem;">
        <strong>${escapeHtml(a.sprint_round)} · ${escapeHtml(String(a.qc_level || "").toUpperCase())}</strong>
        <div style="color:var(--muted);margin-top:0.15rem;">${escapeHtml(a.self_transcript || "Sans transcription")}</div>
        ${aud}
      </div>`;
    }).join("");
}
function hasListeningHint(runner) {
  const ex = runner.exercise;
  return isSofadSkill(runner.skill) && ex.prompt_audio && ex.accepted?.length === 1 &&
    ["dictation", "listen_gap"].includes(ex.feature_tag);
}

// Use the existing key only to locate a useful cue. The server still grades
// the complete answer, including alternative wording and punctuation.
function listeningCue(ex, draft, complete) {
  const words = s => s.normalize("NFC").toLowerCase().match(/\p{L}+/gu) || [];
  const key = ex.accepted[0], target = words(key);
  const gap = ex.feature_tag === "listen_gap";
  const before = ex.sentence_before || "", after = ex.sentence_after || "";
  const sentence = gap ? before + key + after : key;
  const full = gap && words(draft).length > target.length;
  const expected = full ? sentence : key;
  const typed = words(draft), tokens = words(expected);
  const miss = spellingFocus(draft, expected);
  const first = tokens.findIndex((word, i) => word !== typed[i]);
  const info = target.includes("renseignements");
  const inversion = key.match(/[\p{L}]+-(?:t-)?(?:tu|vous|il|elle|on|ils|elles|nous)\b/iu);
  const elision = key.match(/\b(?:j|m|t|s|l|d|n|c|qu)['’]\p{L}+/iu);
  if (complete) {
    if (info) return {
      title:"Des renseignements · information",
      text:"Start with renseigner. Replace -er with -ement, keeping the gn together. Add a silent s for the plural.",
      detail:"rensei<mark>gne</mark>ment<mark>s</mark>",
    };
    if (inversion) return {title:inversion[0], text:"In this question the verb comes before its subject pronoun. Join them with a hyphen."};
    if (elision) return {title:elision[0], text:"The apostrophe marks a dropped vowel. Say the two parts together, then write them from memory."};
    const scheduled = spellingQueue();
    const focus = target.find(w => scheduled.some(item => item.word === w)) ||
      target.reduce((longest,w) => w.length > longest.length ? w : longest, "");
    return {title:focus, text:gap ? "Say the whole sentence without looking at the blank. Then use this word in a different sentence."
      : "Replay the sentence and listen for this word. Then say the sentence again without the recording."};
  }

  const word = miss?.word || tokens[first] || target[0];
  const clue = word?.length > 2 ? `It starts with “${word[0]}” and has ${word.length} letters.` : null;
  if (miss) {
    const wrong = typed[first];
    if (word === "renseignements" && wrong === "renseignement" && /\bdes renseignements\b/i.test(sentence))
      return {title:"Check the ending", text:"Des signals a plural. Which silent letter belongs at the end of the noun?"};
    if (word === "renseignements" && !wrong.includes("gnement"))
      return {title:"Listen for the middle", text:"The sound in the middle is written gn, as in montagne. Keep a vowel between gn and -ment.",
        clue:"The middle is -gne-. Hide the hint and spell the whole word."};
    if (wrong === word.slice(0,-1) && word.endsWith("s"))
      return {title:`Check « ${wrong} »`, text:"Listen to the words around it. Is there a final letter you can’t hear?"};
    return {title:`Check « ${wrong} »`, text:`The model word has ${word.length} letters. Keep the rest of your answer.`,
      clue:`Look closely at the ${wrong[0] !== word[0] ? "beginning" : wrong.at(-1) !== word.at(-1) ? "ending" : "middle"} of the word.`};
  }
  if (info && !typed.length && target.includes("dessin") && target.includes("liam"))
    return {title:"Listen for three ideas", text:"What is the speaker looking for? What kind of class is it? Who is it for?",
      clue:"The French word for “information” is plural here. Listen for the article before it."};
  if (typed.length && first >= 0 && !gap) {
    const anchor = tokens[first - 1];
    return {title:anchor ? `Listen just after « ${anchor} »` : "Replay the opening words",
      text:word === "renseignements" ? "Listen for the plural noun meaning “information”."
        : "Pause there and repeat the next few words aloud before writing them.", clue};
  }
  if (inversion && !draft.includes("-")) return {title:"Which comes first?",
    text:"Listen for the verb before the subject pronoun. What punctuation joins them?", clue:"Use a hyphen between the verb and pronoun."};
  if (elision && !/['’]/.test(draft)) return {title:"Listen for two words that run together",
    text:"A short word loses its final vowel before the next word. Mark that missing vowel with an apostrophe.", clue};
  if (typed.length && first < 0)
    return {title:"One last listen", text:"Read your answer aloud with the recording, then check it."};
  if (gap && /['’]\s*$/.test(before)) return {title:"Start at the apostrophe",
    text:"The consonant before the blank sounds like part of the next word. It’s already written, so start after it.", clue};
  if (gap) return {title:"Listen across the blank",
    text:ex.hint || (target.length === 1 ? "Listen to how the missing word connects to the words beside it." : `Listen for ${target.length} words in the blank.`), clue};
  return {title:"Start with the first few words",
    text:ex.hint || "Replay the clip. Pause at the first natural break and write just that part.", clue};
}

function showListeningHint(drawer, runner) {
  const complete = pState.awaitingAdvance || runner.set.slots[runner.set.current_idx].completed;
  const cue = listeningCue(runner.exercise, activeInputEl().value, complete);
  drawer.innerHTML = `<div class="listening-hint">
    <strong>${escapeHtml(cue.title)}</strong>
    ${cue.detail ? `<p lang="fr">${cue.detail}</p>` : ""}
    <p role="status">${escapeHtml(cue.text)}</p>
    ${cue.clue ? '<button class="btn link" id="hint-more">Another clue</button>' : ""}
    <button class="btn link" id="hint-source">${complete ? "Open textbook" : "Open textbook (may reveal answer)"}</button>
  </div>`;
  persistAssist({used_hint_or_example:true}, activeInputEl()?.value, "transcript");
  if (cue.clue) $("hint-more").onclick = () => {
    drawer.querySelector("[role=status]").textContent = cue.clue;
    $("hint-more").remove();
    focusPracticeInput();
  };
  $("hint-source").onclick = () => openRunnerContext(true);
}

// Inline practice context: listening hint, SOFAD textbook or skill rule.
function closeRunnerContext() {
  const drawer = $("runner-context-drawer");
  drawer.querySelectorAll("audio").forEach(el => el.pause());
  drawer.replaceChildren();
  drawer.style.display = "none";
  $("btn-runner-context").setAttribute("aria-expanded","false");
}

$("btn-runner-context").addEventListener("click", () => {
  if ($("runner-context-drawer").style.display !== "none") return closeRunnerContext();
  openRunnerContext();
});

async function openRunnerContext(textbook = false) {
  const drawer = $("runner-context-drawer"), runner = pState.runner;
  if (!runner?.skill) return;
  $("runner-options").open = false;
  $("btn-runner-context").setAttribute("aria-expanded","true");
  const loading = document.createElement("span");
  loading.setAttribute("role","status");
  loading.textContent = "Loading";
  drawer.replaceChildren(loading);
  drawer.style.display = "block";
  if (!textbook && hasListeningHint(runner)) return showListeningHint(drawer, runner);
  // Closing, reopening or advancing removes this request's marker.
  try {
    await renderRunnerContext(drawer, runner, loading);
  } catch {
    if (!loading.isConnected) return;
    const retry = document.createElement("button");
    retry.className = "btn link";
    retry.textContent = "Retry";
    retry.onclick = () => openRunnerContext(textbook);
    loading.textContent = "Couldn’t load the hint. ";
    drawer.append(retry);
  }
}

async function renderRunnerContext(drawer, runner, loading) {
  const sk = runner.skill;
  if (isSofadSkill(sk)) {
    const readings = await fetchSofadReadings(sk.episode);
    if (!loading.isConnected) return;
    if (!readings.length) throw Error("No readings");
    const list = lessonPages(readings);
    const ref = workbookRef(runner);
    const track = ref?.track && list.find(r => r.audio_clip_id === `sofad_cxn2_sa${ref.sa}_a${ref.track}`);
    const page = ref && list.find(r => r.section_kind === "savoirs" &&
      Number(r.source_ref.match(/p\.\s*(\d+)/i)?.[1]) === ref.page);
    const selected = track || page || lessonBookmark(list, sk);
    await renderLesson(drawer, selected ? [selected] : [], selected);
  } else {
    drawer.innerHTML = `<div style="font-size:0.84rem;"><strong>${escapeHtml(sk.title)}</strong> — ${escapeHtml(sk.one_sentence_rule)}</div>`;
    await persistAssist({used_hint_or_example:true}, activeInputEl()?.value, "lesson");
  }
}

loadPracticeHome();

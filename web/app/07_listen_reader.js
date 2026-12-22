// Unified Listen & Read + Home Companion + Inline Runner Context
const immState = {
  loaded: false,
  sub: "podcasts",
  podcasts: [],
  sofadAudio: [],
  readings: [],
  activeClip: null,
  looping: false,
  sourceRead: null,
};

async function fetchImmersionData(kind) {
  const res = await apiFetch(`/api/podcasts/clips?kind=${encodeURIComponent(kind)}&limit=80`, {signal:AbortSignal.timeout(8000)});
  if (!res.ok) return [];
  const data = await res.json();
  return data.clips || [];
}

const moduleReadingsCache = new Map();
async function fetchSofadReadings(episode = null) {
  if (episode == null) return requestReadings();
  const loaded = immState.readings.filter(r => r.episode === episode);
  if (loaded.length) return loaded;
  if (moduleReadingsCache.has(episode)) return moduleReadingsCache.get(episode);
  // Share in-flight requests with the lesson intro and spelling practice.
  const request = requestReadings(episode);
  moduleReadingsCache.set(episode, request);
  try {
    const readings = await request;
    if (!readings.length) moduleReadingsCache.delete(episode);
    return readings;
  } catch (error) {
    moduleReadingsCache.delete(episode);
    throw error;
  }
}

async function requestReadings(episode = null) {
  const q = episode != null ? `&episode=${encodeURIComponent(episode)}` : "";
  const res = await apiFetch(`/api/lessons/readings?course_id=sofad_cxn2${q}`, {signal:AbortSignal.timeout(8000)});
  if (!res.ok) return [];
  const data = await res.json();
  return data.readings || [];
}

async function loadReadings() {
  if (immState.readings.length) return;
  immState.loadingReadings ??= fetchSofadReadings().catch(() => []);
  immState.readings = await immState.loadingReadings;
  immState.loadingReadings = null;
}

function renderImmersionAudioPane() {
  const list = immState.sub === "sofad-audio" ? immState.sofadAudio : immState.podcasts;
  const filterSel = $("imm-show-filter");
  const shows = [...new Set(list.map((c) => c.feed_name || c.source_title))].sort();
  const prevVal = filterSel.value || "ALL";
  filterSel.innerHTML = `<option value="ALL">All (${list.length})</option>` +
    shows.map((sh) => `<option value="${escapeHtml(sh)}">${escapeHtml(sh)}</option>`).join("");
  filterSel.value = shows.includes(prevVal) ? prevVal : "ALL";
  const filtered = filterSel.value === "ALL" ? list : list.filter((c) => (c.feed_name || c.source_title) === filterSel.value);

  if (!immState.activeClip || !filtered.some((c) => c.id === immState.activeClip.id)) {
    immState.activeClip = filtered[0] || null;
  }
  renderActiveImmersionClip(filtered);

  const box = $("imm-clip-list");
  box.innerHTML = "";
  let previous;
  filtered.forEach((c, i) => {
    if (c.source_title !== previous) {
      const heading = document.createElement("h3");
      heading.textContent = previous = c.source_title;
      box.append(heading);
    }
    const row = document.createElement("button");
    if (immState.activeClip?.id === c.id) row.setAttribute("aria-current","true");
    row.innerHTML = `<span>Clip ${i+1}</span><span>${Math.round(c.wpm || 0)} wpm · ${Math.round(c.duration_secs || 0)}s</span>`;
    row.addEventListener("click", () => {
      immState.activeClip = c;
      $("imm-browser").open = false;
      renderImmersionAudioPane();
      $("btn-imm-play").focus();
      playImmersion();
    });
    box.appendChild(row);
  });
}

function renderActiveImmersionClip(filtered) {
  const c = immState.activeClip;
  const el = $("imm-audio");
  $("imm-save-status").textContent = "";
  $("imm-player").hidden = !c;
  const compBtn = $("btn-imm-comprehension");
  const compBox = $("imm-comprehension");
  const recalledBtn = $("btn-imm-recalled");
  if (compBtn) compBtn.disabled = !c;
  if (recalledBtn) recalledBtn.disabled = !c;
  if (compBox) {
    invalidateComprehensionQuestions(compBox);
    compBox.hidden = true;
    compBox.replaceChildren();
  }
  if (!c) {
    $("imm-clip-title").textContent = "No clips available yet";
    el.pause();
    el.removeAttribute("src");
    delete el.dataset.clipId;
    el.load();
    return;
  }
  if (compBtn) compBtn.onclick = () => loadComprehensionQuestions(c.id, compBox);
  if (recalledBtn) recalledBtn.onclick = async () => {
    if (!c || recalledBtn.disabled) return;
    recalledBtn.disabled = true;
    const statusEl = $("imm-save-status");
    statusEl.textContent = uiT("saving", "Saving…");
    if (immState.sourceRead?.clipId === c.id) await immState.sourceRead.promise;
    const result = await setContentProgress({
      content_type: "podcast_clip",
      content_id: c.id,
      status: "reviewed",
      title: c.source_title,
      source_ref: [c.feed_name, c.source_title].filter(Boolean).join(" — "),
    });
    if (result?.recall) {
      statusEl.textContent = "";
      openContentRecall(result.recall, {
        title: uiT("recall_clip_title", "Now recall one word from this clip"),
        item: { source_type: "podcast_clip", source_ref: [c.feed_name, c.source_title].filter(Boolean).join(" — ") },
      });
    } else {
      recalledBtn.disabled = false;
      statusEl.textContent = result ? uiT("clip_saved_recall", "Saved for spaced recall.") : uiT("could_not_save", "Couldn’t save. Try again.");
    }
  };
  $("imm-clip-title").textContent = c.source_title;
  const feed = c.feed_name && c.feed_name.trim().toLowerCase() !== c.source_title.trim().toLowerCase() ? `${c.feed_name} · ` : "";
  $("imm-clip-meta").textContent = `${feed}Clip ${filtered.findIndex(x => x.id === c.id)+1} of ${filtered.length}`;
  $("btn-imm-next").hidden = filtered.length < 2;
  if (el.dataset.clipId !== c.id) {
    el.pause();
    immState.sourceRead = null;
    el.dataset.clipId = c.id;
    el.src = c.audio_url;
    el.loop = immState.looping;
    $("imm-error").textContent = "";
    $("imm-transcript-box").hidden = true;
    $("btn-imm-toggle-tr").setAttribute("aria-expanded","false");
    $("btn-imm-toggle-tr").textContent = "Show transcript";
    updateImmersionPlayer();
  }
  const tokens = c.transcript.trim().split(/\s+/);
  const aligned = c.word_timestamps?.length === tokens.length &&
    tokens.every((t,i) => t === c.word_timestamps[i].word.trim());
  $("imm-transcript-box").innerHTML = glossifyText(c.transcript.trim(), {
    times:aligned ? c.word_timestamps.map(w => [w.start_ms,w.end_ms]) : [],
    sourceRef: `${c.feed_name} — ${c.source_title}`,
    clipId: c.id,
    context: c.transcript,
    isActivePrompt: false,
  });
}

function lessonSkills(r) {
  const base = `sofad_cxn2_sa${r.episode || 1}`;
  const ids = [base, base + "_savoirs"];
  if (["savoirs", "vocab"].includes(r.section_kind)) ids.reverse();
  return ids.map(id => pState.home?.skills.find(s => s.id === id)).filter(Boolean);
}

function lessonPages(readings) {
  return readings.flatMap(r => {
    if (r.section_kind !== "magazine") return [r];
    const pages = r.body_fr.split(/^### Page (\d+)\s*$/m);
    const result = [];
    for (let i = 1; i < pages.length; i += 2) {
      result.push({...r, id:`${r.id}:${pages[i]}`, page:Number(pages[i]), body_fr:pages[i+1].trim()});
    }
    return result.length ? result : [r];
  });
}

function lessonBookmark(list, sk) {
  const saved = sessionStorage.getItem("lesson:" + sk.id);
  const kind = sk.id.endsWith("_savoirs") ? "savoirs" : "dialogue";
  return list.find(r => r.id === saved) || list.find(r => r.section_kind === kind) || list[0];
}

function openLesson(sk, nextUnread = false) {
  $("reader-sa-select").value = String(sk.episode);
  $("reader-kind-select").value = "ALL";
  immState.lessonSkill = sk;
  immState.nextUnread = nextUnread;
  immState.sub = "reader";
  switchView("view-listen");
}

function recordLessonHelp(episode) {
  const runner = pState.runner;
  if (isSofadSkill(runner?.skill) && runner.skill.episode === episode && runner.set.intro_dismissed) {
    persistAssist({used_hint_or_example:true}, activeInputEl()?.value, "lesson");
  }
}

function renderReaderList() {
  const sk = immState.lessonSkill;
  immState.lessonSkill = null;
  if (sk) {
    const saved = sessionStorage.getItem("lesson:" + sk.id);
    const bookmarked = !immState.nextUnread && immState.readings.find(r => r.id === saved);
    $("reader-kind-select").value = bookmarked?.section_kind || moduleReadings(sk)[0]?.section_kind || "ALL";
  }
  const saVal = $("reader-sa-select").value;
  const kindVal = $("reader-kind-select").value;
  const list = lessonPages(immState.readings.filter((r) => {
    if (saVal !== "ALL" && String(r.episode) !== saVal) return false;
    if (kindVal !== "ALL" && r.section_kind !== kindVal) return false;
    return true;
  }));
  const box = $("reader-list");
  const pending = sk && immState.nextUnread && moduleReadings(sk).find(r => !reviewed(r));
  const selected = sk ? pending || lessonBookmark(list, sk) :
    list.find(r => r.id === sessionStorage.getItem("lesson:last"));
  renderLesson(box, list, selected || list[0]);
  if (sk) box.scrollIntoView({block:"start"});
}

function addPluralRecall(box, onComplete = null) {
  const pairs = [];
  for (const table of box.querySelectorAll(".reading-table")) {
    const headers = Array.from(table.tHead.rows[0].cells, c => c.textContent);
    if (headers.slice(-2).join("|") !== "Singulier|Pluriel") continue;
    for (const row of table.querySelectorAll("tbody tr")) {
      const cells = Array.from(row.querySelectorAll("td"), c => c.textContent.trim());
      if (cells.length >= 2 && cells.slice(-2).every(Boolean)) pairs.push(cells.slice(-2));
    }
  }
  if (!pairs.length) return;
  if (onComplete) {
    const offset = Number(localStorage.getItem("plural-offset") || 0) % pairs.length;
    pairs.push(...pairs.splice(0, offset));
    localStorage.setItem("plural-offset", String((offset + 3) % pairs.length));
    pairs.splice(3);
  }
  const body = box.querySelector(".reading-body");
  const panel = document.createElement("div");
  panel.className = "recall-pair";
  body.after(panel);
  let index = 0;
  function show() {
    body.hidden = true;
    panel.innerHTML = `<h3 class="recall-word" lang="fr">${escapeHtml(pairs[index][0])}</h3>
      <label for="${box.id}-plural">Say or type the plural with its article.</label>
      <input id="${box.id}-plural" class="practice-input" lang="fr" placeholder="Type the plural…" autocomplete="off" autocorrect="off" spellcheck="false">
      <div role="status"></div>
      <strong lang="fr" hidden>${escapeHtml(pairs[index][1])}</strong>
      <button type="button" class="btn primary" data-recall-flip>Show plural</button>
      <div class="lesson-note">Self-check · ${index + 1} of ${pairs.length}</div>
      <button type="button" class="btn link" data-recall-back>Back to rule</button>
      ${onComplete ? '<button type="button" class="btn link" data-recall-skip>Skip to practice</button>' : ""}
      <div class="lesson-nav" style="justify-content:center;gap:0.4rem;margin-top:0.3rem;">
        <button type="button" class="btn link" data-recall-ask>Ask AI</button>
        <button type="button" class="btn link" data-recall-note>Feedback</button>
      </div>`;
    const flip = panel.querySelector("[data-recall-flip]");
    const back = panel.querySelector("[data-recall-back]");
    const skip = panel.querySelector("[data-recall-skip]");
    if (skip) skip.onclick = dismissLearnCard;
    const askBtn = panel.querySelector("[data-recall-ask]");
    if (askBtn) askBtn.onclick = () => openAskDialog({
      surface: "guided_plural",
      label: "Pluriel des noms",
      context: `Autoévaluation du pluriel en français.\nMot singulier : « ${pairs[index][0]} »\nConsigne : dire ou écrire le pluriel avec son article.\nExplique la règle ou donne un indice sans écrire directement la forme au pluriel.`,
    });
    const noteBtn = panel.querySelector("[data-recall-note]");
    if (noteBtn) noteBtn.onclick = openFeedbackDialog;
    const input = panel.querySelector("input");
    const accents = practiceAccents.cloneNode(true);
    bindAccentBar(accents, () => input);
    input.after(accents);
    const status = panel.querySelector("[role=status]");
    const answer = panel.querySelector("strong[hidden]");
    const normalize = s => s.normalize("NFC").trim().toLowerCase().replace(/’/g,"'").replace(/\s+/g," ");
    input.oninput = () => { flip.textContent = input.value.trim() ? "Check plural" : "Show plural"; };
    input.onkeydown = e => {
      if (e.key === "Enter" && !e.isComposing) {
        e.preventDefault();
        e.stopPropagation();
        flip.click();
      }
    };
    let tried = false;
    flip.onclick = () => {
      if (answer.hidden) {
        const attempt = normalize(input.value);
        const matches = attempt === normalize(answer.textContent);
        if (attempt && !matches && !tried) {
          tried = true;
          const [article,...noun] = normalize(answer.textContent).split(" ");
          const [given,...rest] = attempt.split(" ");
          status.textContent = rest.join(" ") === noun.join(" ") && given !== article
            ? "The noun is right. Check the article."
            : given === article ? "The article is right. Check the noun." : "Check the article and the noun.";
          input.focus();
          return;
        }
        input.readOnly = true;
        input.hidden = matches || !attempt;
        panel.querySelector("label").hidden = true;
        accents.remove();
        const singularArticle = normalize(pairs[index][0]).split(" ")[0];
        const pluralArticle = normalize(answer.textContent).split(" ")[0];
        status.textContent = matches ? "Correct." : !attempt ? ""
          : attempt.split(" ").slice(1).join(" ") === normalize(answer.textContent).split(" ").slice(1).join(" ") &&
            ["le","la"].includes(singularArticle) && pluralArticle === "les"
            ? "The noun is right. Keep the definite article: le and la become les." : "Not quite.";
        answer.hidden = false;
        flip.textContent = index + 1 < pairs.length ? "Next example" : onComplete ? "Apply it in context" : "Repeat examples";
        flip.focus();
      } else {
        if (onComplete && index + 1 === pairs.length) return onComplete();
        index = (index + 1) % pairs.length;
        show();
      }
    };
    back.onclick = reset;
    input.focus();
  }
  function reset() {
    body.hidden = false;
    panel.innerHTML = `<button type="button" class="btn${onComplete ? " primary" : ""}">Try ${pairs.length} examples from memory</button>
      <div class="lesson-nav" style="justify-content:center;gap:0.4rem;margin-top:0.3rem;">
        <button type="button" class="btn link" data-recall-ask>Ask AI</button>
        <button type="button" class="btn link" data-recall-note>Feedback</button>
      </div>`;
    panel.querySelector("button").onclick = () => {
      index = 0;
      show();
      box.scrollIntoView({block:"start"});
    };
    const askBtn = panel.querySelector("[data-recall-ask]");
    if (askBtn) askBtn.onclick = () => openAskDialog({
      surface: "guided_plural",
      label: "Pluriel des noms",
      context: "Autoévaluation du pluriel en français. Explique la règle ou donne un indice sans écrire directement la forme au pluriel.",
    });
    const noteBtn = panel.querySelector("[data-recall-note]");
    if (noteBtn) noteBtn.onclick = openFeedbackDialog;
  }
  reset();
  return true;
}

function recordVisibleReading(box, reading, generation = null) {
  const id = String(reading?.id || "").split(":")[0];
  const text = box?.querySelector(".reading-body");
  const paper = box?.querySelector(".page-paper");
  const image = paper?.querySelector("img");
  const textVisible = text && !text.hidden && text.getClientRects().length;
  const paperVisible = paper && !paper.hidden && image?.complete && image.naturalWidth > 0 && image.getClientRects().length;
  const surface = textVisible ? text : paperVisible ? paper : null;
  if (!id || !surface?.isConnected) return Promise.resolve(null);
  if (generation !== null) {
    const article = surface.closest("article");
    if (article?.dataset.readingGeneration !== String(generation) || article.dataset.readingId !== id) {
      return Promise.resolve(null);
    }
  }
  return recordSourceRead("reading", id);
}

function renderLesson(box, list, r) {
  closeGlossaryPopover();
  box.querySelectorAll("audio").forEach(el => el.pause());
  const inline = box.id === "runner-context-drawer";
  const guided = !inline && $("view-listen").classList.contains("guided");
  const generation = String(Number(box.dataset.readingGeneration || 0) + 1);
  const readingId = String(r?.id || "").split(":")[0];
  box.dataset.readingGeneration = generation;
  let sourceRead = Promise.resolve(null);
  if (list.length === 0) {
    box.innerHTML = `<div class="card" style="font-size:0.86rem;color:var(--muted);">No textbook or magazine readings loaded for this filter yet.</div>`;
    return sourceRead;
  }
  const index = list.indexOf(r);
  const skills = lessonSkills(r);
  const active = pState.runner?.skill;
  const owner = inline ? active : skills[0];
  sessionStorage.setItem("lesson:last", r.id);
  if (owner && r.episode) sessionStorage.setItem("lesson:" + owner.id, r.id);
  const source = r.page ? `SOFAD CXN-2 · Magazine p. ${r.page}` : r.source_ref;
  box.innerHTML = `<article class="${inline ? "" : "reading-card"}" data-reading-id="${escapeHtml(readingId)}" data-reading-generation="${generation}">
    <div class="lesson-nav">
      <button class="btn prev" aria-label="Previous reading" ${index ? "" : "disabled"}>←</button>
      <select class="field" aria-label="Reading"></select>
      <button class="btn next" aria-label="Next reading" ${index === list.length - 1 ? "disabled" : ""}>→</button>
    </div>
    <div class="lesson-note">${r.episode ? `Module ${r.episode} · ` : ""}Reading ${index + 1} of ${list.length} · ${escapeHtml(source.replace(/^SOFAD CXN-2 · SA\d+ · /, ""))}</div>
    <h2 lang="fr">${escapeHtml(r.page === 2 || r.page === 3 ? r.body_fr.split("\n\n").slice(0,2).join(" ") : r.title)}</h2>
    <div class="lesson-nav tools"></div>
    ${r.audio_clip_id ? `<audio controls preload="none" src="/api/player/audio/${encodeURIComponent(r.audio_clip_id)}" style="width:100%"></audio>` : ""}
    <div class="page-paper" hidden></div>
    <div lang="fr" class="reading-body ${r.page === 1 ? "ribbons" : ""}">${renderReadingBodyHtml(r.body_fr,
      {sourceRef:source, clipId:r.audio_clip_id || ""}, r.section_kind)}</div>
    <div class="lesson-next"><div class="lesson-note next-label"></div><div class="lesson-nav actions"></div></div>
  </article>`;
  if (r.section_kind === "savoirs") addPluralRecall(box);
  if (inline || guided) {
    box.querySelector(".lesson-nav").remove();
  } else {
    const select = box.querySelector("select");
    list.forEach(item => select.add(new Option(
      `${item.episode ? `SA ${item.episode}` : "Intro"} · ${item.page ? `Magazine p. ${item.page}` : item.title}`, item.id)));
    select.selectedIndex = index;
    const go = i => {
      renderLesson(box, list, list[i]);
      box.querySelector("select").focus({preventScroll:true});
    };
    select.onchange = () => go(select.selectedIndex);
    box.querySelector(".prev").onclick = () => go(index - 1);
    box.querySelector(".next").onclick = () => go(index + 1);
  }
  const action = (label, fn, primary = false, target = ".actions") => {
    const btn = document.createElement("button");
    btn.className = primary ? "btn primary" : "btn";
    btn.textContent = label;
    btn.onclick = fn;
    box.querySelector(target).append(btn);
    return btn;
  };
  if (inline) {
    action("Back to practice", () => $("btn-runner-context").click());
  } else {
    const sk = guided ? pState.home.skills.find(s => s.id === decision.skill_id) : skills[0];
    if (sk) {
      const related = moduleReadings(sk);
      const markable = guided || related.includes(r);
      const update = () => {
        box.querySelector(".next-label").textContent = !guided && markable
          ? `Module ${sk.episode} · ${related.filter(reviewed).length} / ${related.length} readings reviewed` : "";
      };
      update();
      if (markable) {
        const mark = action(!guided && reviewed(r) ? "✓ Reviewed" : "Mark reviewed", async () => {
          mark.disabled = true;
          try {
            await sourceRead;
            if (!await toggleReadingReviewed(r, sk, guided)) {
              mark.textContent = "Couldn’t save. Try again";
              return;
            }
            mark.textContent = reviewed(r) ? "✓ Reviewed" : "Mark reviewed";
            update();
          } finally {
            mark.disabled = false;
          }
        }, guided);
      }
    }
  }
  recordLessonHelp(r.episode);
  if (r.page) {
    const paper = box.querySelector(".page-paper");
    const text = box.querySelector(".reading-body");
    const toggle = action("Original page", async () => {
      const show = paper.hidden;
      paper.hidden = !show;
      text.hidden = show;
      toggle.textContent = show ? "Read text" : "Original page";
      if (!show || paper.childElementCount) {
        sourceRead = recordVisibleReading(box, r, generation);
        return;
      }
      const img = new Image();
      img.alt = source;
      paper.replaceChildren(img);
      try {
        const res = await apiFetch(`/api/lessons/magazine/${r.page}`);
        if (!res.ok) throw new Error();
        const url = URL.createObjectURL(await res.blob());
        try {
          img.src = url;
          await img.decode();
          img.onclick = () => img.classList.toggle("zoomed");
          if (paper.hidden) return;
          sourceRead = recordVisibleReading(box, r, generation);
        } finally { URL.revokeObjectURL(url); }
      } catch {
        if (paper.hidden) {
          paper.replaceChildren();
          return;
        }
        paper.hidden = true;
        paper.replaceChildren();
        text.hidden = false;
        sourceRead = recordVisibleReading(box, r, generation);
        toggle.textContent = "Retry original page";
      }
    }, false, ".tools");
    if (r.page !== 1 || !r.body_fr.includes("\n- ")) toggle.click();
  }
  sourceRead = recordVisibleReading(box, r, generation);
  return sourceRead;
}

async function renderListenPhrases() {
  renderGlossNotes();
  const res = await apiFetch("/api/missed-phrases");
  if (!res.ok) return;
  const {phrases = []} = await res.json();
  $("listen-phrases-count").textContent = `${phrases.length} phrase${phrases.length === 1 ? "" : "s"}`;
  $("listen-phrases-body").innerHTML = phrases.map(p => `
    <details><summary lang="fr">${escapeHtml(p.french_phrase)}</summary>
      <p>${escapeHtml(p.english_gloss)} · ${escapeHtml(p.provenance?.source_ref || "")}</p>
      ${p.audio_clip_ref ? `<audio controls preload="none" src="/api/player/audio/${encodeURIComponent(p.audio_clip_ref)}"></audio>` : ""}
    </details>`).join("") || "Save a phrase to include it in your recall warm-up.";
}

function leaveListenPane() {
  closeGlossaryPopover();
  invalidateComprehensionQuestions($("imm-comprehension"));
  if (immState.sub === "pod-drill") {
    invalidateComprehensionQuestions($("pdrill-comprehension"));
    pDrillState.generation++;
    pDrillState.path = null;
    setDrillRange(null, false);
  }
  document.querySelectorAll("#view-listen audio").forEach(el => el.pause());
  if (immState.sub === "speak") {
    cancelMainSpeak();
    speakContext = speakCustomPrompt = null;
  }
}

async function selectListenSubtab(sub) {
  if (sub !== immState.sub) leaveListenPane();
  immState.sub = sub;
  $("listen-subtabs").value = sub;
  $("listen-pane-audio").style.display = (sub === "podcasts" || sub === "sofad-audio") ? "block" : "none";
  $("listen-pane-pod-drill").style.display = sub === "pod-drill" ? "block" : "none";
  $("listen-pane-speak").style.display = sub === "speak" ? "block" : "none";
  $("listen-pane-reader").style.display = sub === "reader" ? "block" : "none";
  $("listen-pane-phrases").style.display = sub === "phrases" ? "block" : "none";
  if (sub === "podcasts" || sub === "sofad-audio") {
    const key = sub === "podcasts" ? "podcasts" : "sofadAudio";
    if (!immState[key].length) {
      $("imm-clip-title").textContent = "Loading";
      $("imm-player").hidden = true;
      immState[key] = await fetchImmersionData(sub === "podcasts" ? "podcast" : "sofad").catch(() => []);
    }
    if (immState.sub === sub) renderImmersionAudioPane();
  } else if (sub === "pod-drill") {
    await loadNextPodcastDrill();
  } else if (sub === "speak") {
    renderSpeakPrompt();
    if (speakContext) return;
    await loadMainSpeakAttempts();
  } else if (sub === "reader") {
    await loadReadings();
    if (immState.sub === "reader" && $("view-listen").classList.contains("active")) renderReaderList();
  } else if (sub === "phrases") {
    await renderListenPhrases();
  }
}

async function ensureListenLoaded() {
  immState.loaded = true;
  await selectListenSubtab(immState.sub);
}

$("listen-subtabs").onchange = e => selectListenSubtab(e.target.value);
$("imm-show-filter").addEventListener("change", renderImmersionAudioPane);
$("reader-sa-select").addEventListener("change", renderReaderList);
$("reader-kind-select").addEventListener("change", renderReaderList);
$("btn-listen-phrases-refresh").addEventListener("click", renderListenPhrases);

const immAudio = $("imm-audio");
immAudio.addEventListener("timeupdate", () => {
  if (immersionWordEnd !== null && !immAudio.seeking && immAudio.currentTime >= immersionWordEnd) immAudio.pause();
});
for (const event of ["pause","emptied","ended"]) {
  immAudio.addEventListener(event, () => { immersionWordEnd = null; });
}
function updateImmersionPlayer() {
  const playing = !immAudio.paused && !immAudio.ended;
  const play = $("btn-imm-play"), seek = $("imm-seek");
  const duration = Number.isFinite(immAudio.duration) ? immAudio.duration : immState.activeClip?.duration_secs || 0;
  const clock = s => `${Math.floor(s / 60)}:${String(Math.floor(s % 60)).padStart(2, "0")}`;
  play.setAttribute("aria-label", playing ? "Pause" : "Play");
  play.querySelector("path").setAttribute("d", playing ? "M5 4h5v16H5z M14 4h5v16h-5z" : "M6 3 21 12 6 21Z");
  seek.max = duration || 1;
  seek.value = immAudio.currentTime;
  seek.style.setProperty("--played", `${100 * seek.value / seek.max}%`);
  seek.disabled = !duration;
  $("imm-time").textContent = `${clock(immAudio.currentTime)} / ${clock(duration)}`;
  seek.setAttribute("aria-valuetext", $("imm-time").textContent);
}
for (const event of ["play","pause","ended","durationchange","timeupdate"]) {
  immAudio.addEventListener(event, updateImmersionPlayer);
}
async function playImmersion() {
  $("imm-error").textContent = "";
  const clip = immState.activeClip;
  if (immAudio.error) immAudio.load();
  try {
    await immAudio.play();
    if (clip?.id) {
      const promise = recordSourceRead("podcast_clip", clip.id);
      immState.sourceRead = { clipId: clip.id, promise };
      await promise;
    }
  } catch (error) {
    if (error.name !== "AbortError") $("imm-error").textContent = "Couldn’t play this clip. Try again.";
  }
}
$("btn-imm-play").onclick = () => immAudio.paused ? playImmersion() : immAudio.pause();
$("imm-seek").oninput = e => { immersionWordEnd = null; immAudio.currentTime = Number(e.target.value); };
$("imm-volume").oninput = e => { immAudio.volume = Number(e.target.value); };
$("imm-speed").onchange = e => { immAudio.defaultPlaybackRate = immAudio.playbackRate = Number(e.target.value); };
$("btn-imm-settings").onclick = () => {
  const panel = $("imm-settings");
  panel.hidden = !panel.hidden;
  $("btn-imm-settings").setAttribute("aria-expanded", String(!panel.hidden));
};
$("btn-imm-loop").addEventListener("click", () => {
  immState.looping = !immState.looping;
  $("imm-audio").loop = immState.looping;
  $("btn-imm-loop").setAttribute("aria-pressed", String(immState.looping));
});
$("btn-imm-toggle-tr").addEventListener("click", () => {
  const box = $("imm-transcript-box");
  box.hidden = !box.hidden;
  $("btn-imm-toggle-tr").setAttribute("aria-expanded", String(!box.hidden));
  $("btn-imm-toggle-tr").textContent = box.hidden ? "Show transcript" : "Hide transcript";
  const clip = immState.activeClip;
  if (!box.hidden && box.getClientRects().length && clip?.id) {
    const promise = recordSourceRead("podcast_clip", clip.id);
    immState.sourceRead = { clipId: clip.id, promise };
  }
});
$("btn-imm-next").addEventListener("click", () => {
  const list = immState.sub === "sofad-audio" ? immState.sofadAudio : immState.podcasts;
  const sh = $("imm-show-filter").value;
  const filtered = sh === "ALL" ? list : list.filter((c) => (c.feed_name || c.source_title) === sh);
  if (!filtered.length) return;
  const curIdx = filtered.findIndex((c) => c.id === immState.activeClip?.id);
  immState.activeClip = filtered[(curIdx + 1) % filtered.length];
  renderImmersionAudioPane();
  playImmersion();
});
$("btn-imm-save-clip").addEventListener("click", async () => {
  const c = immState.activeClip;
  if (!c) return;
  const res = await apiFetch("/api/missed-phrases", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({
      french_phrase: c.transcript.slice(0, 260),
      english_gloss: `Extrait audio (${c.dialect}, ${Math.round(c.wpm || 0)} WPM)`,
      qc_level: $("band-select")?.value || "qc3",
      source_ref: `${c.feed_name} — ${c.source_title}`,
      audio_clip_ref: c.id,
    }),
  });
  if (immState.activeClip === c) $("imm-save-status").textContent = res.ok ? "Phrase saved." : "Couldn’t save phrase.";
});

function startPathDrill(step) {
  pDrillState.path = step;
  openPodcastDrill();
}

async function returnToPractice() {
  const generation = pDrillState.generation;
  if (pDrillState.inFlight === generation) return;
  pDrillState.inFlight = generation;
  localStorage.setItem("podcast:resumeAfter", String(Date.now()+86400000));
  await loadPracticeHome();
  if (generation !== pDrillState.generation) return;
  switchView("view-practice");
  runDecision(nextPractice(), "handoff");
}

function openPodcastDrill() {
  immState.sub = "pod-drill";
  switchView("view-listen");
}

// --- Podcast comprehension questions (AI-grounded draft + self-check) ---
const comprehensionRequests = new WeakMap();
function invalidateComprehensionQuestions(box) {
  if (box) comprehensionRequests.set(box, null);
}
function comprehensionRequestIsCurrent(box, request) {
  return box.isConnected && comprehensionRequests.get(box) === request;
}

function showStaleComprehension(status, reload, recall = false) {
  const fr = uiLang === "fr";
  status.textContent = fr ? "Ces questions ne sont plus à jour." : "These questions are out of date.";
  const refresh = document.createElement("button");
  refresh.type = "button";
  refresh.className = "btn";
  refresh.textContent = recall
    ? (fr ? "Actualiser la file de révision" : "Refresh recall queue")
    : (fr ? "Actualiser les questions" : "Reload questions");
  refresh.onclick = reload;
  status.append(" ", refresh);
}

function comprehensionQuestionHtml(q, idx, opts = {}) {
  const kind = ({ main_idea: "Main idea", detail: "Detail", inference: "Inference" })[q.kind] || "Question";
  const promptHtml = glossifyText(q.question || "", {
    sourceRef: opts.sourceRef || "",
    clipId: opts.clipId || "",
    context: q.question || "",
    isActivePrompt: false,
  });
  const ideas = (q.key_ideas || []).filter(Boolean);
  return `<div class="comprehension-q" data-question-id="${escapeHtml(q.question_id || q.id || "")}">
    <div class="comprehension-eyebrow">Question ${idx + 1} · ${escapeHtml(kind)}</div>
    <p class="comprehension-prompt" lang="fr">${promptHtml}</p>
    <textarea class="field comp-answer" placeholder="Réponds en français (optionnel)…" aria-label="Réponse à la question ${idx + 1}"></textarea>
    <div class="lesson-nav" style="justify-content:flex-start;flex-wrap:wrap;gap:0.4rem;margin-top:0.35rem;">
      <button type="button" class="btn comp-reveal">Show key ideas</button>
      <button type="button" class="btn primary comp-grade" data-grade="3" hidden>Got it</button>
      <button type="button" class="btn comp-grade" data-grade="1" hidden>Review sooner</button>
    </div>
    <div class="comp-key" hidden>
      ${ideas.length ? `<div class="lesson-note">Key ideas · AI draft for self-check</div><ul>${ideas.map((idea) => `<li lang="fr">${escapeHtml(idea)}</li>`).join("")}</ul>` : ""}
      <div class="lesson-note">Evidence from the transcript</div>
      <blockquote lang="fr">${escapeHtml(q.evidence_quote || "")}</blockquote>
      <div class="lesson-note" style="margin-top:0.35rem;">Self-check only — not an official answer key.</div>
    </div>
    <div class="comp-status lesson-note" role="status" style="margin-top:0.3rem;"></div>
  </div>`;
}

function wireComprehensionCard(card, clipId, question, opts = {}) {
  const reveal = card.querySelector(".comp-reveal");
  const key = card.querySelector(".comp-key");
  const grades = [...card.querySelectorAll(".comp-grade")];
  const status = card.querySelector(".comp-status");
  if (!reveal || !key || !grades.length) return;
  const questionId = question?.question_id || question?.id;
  const isCurrent = () => card.isConnected && (!opts.isCurrent || opts.isCurrent());
  let usedReveal = false;
  let sourceRead = Promise.resolve(null);
  reveal.onclick = () => {
    usedReveal = true;
    key.hidden = false;
    reveal.hidden = true;
    grades.forEach((btn) => { btn.hidden = false; });
    if (key.getClientRects().length) sourceRead = recordSourceRead("podcast_clip", clipId);
  };
  grades.forEach((btn) => {
    btn.onclick = async () => {
      if (btn.disabled || !questionId || !clipId || !isCurrent()) return;
      grades.forEach((b) => { b.disabled = true; });
      try {
        await sourceRead;
        if (!isCurrent()) return;
        const res = await apiFetch("/api/podcasts/comprehension/review", {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({
            clip_id: clipId,
            question_id: questionId,
            grade: Number(btn.dataset.grade),
            used_reveal: usedReveal || !key.hidden,
            response_text: card.querySelector(".comp-answer")?.value || "",
          }),
        });
        if (res.status === 409) {
          if (isCurrent()) showStaleComprehension(status, opts.onStale, Boolean(opts.onGraded));
          return;
        }
        if (!res.ok) throw new Error();
        const data = await res.json();
        if (!isCurrent()) return;
        const when = data.next_review_at ? fmtRecallDate(data.next_review_at) : "";
        status.textContent = when ? `Saved · next recall ${when}` : "Saved";
        if (opts.onGraded) opts.onGraded(data);
        else loadPracticeHome();
      } catch (_) {
        if (!isCurrent()) return;
        grades.forEach((b) => { b.disabled = false; });
        status.textContent = "Couldn’t save your self-check. Try again.";
      }
    };
  });
}

function renderComprehensionData(box, data, opts = {}) {
  const questions = data.questions || [];
  const ai = data.origin === "ai_generated";
  const originLabel = ai ? "AI draft · transcript-grounded" : "Guided fallback";
  const note = ai
    ? "AI-generated comprehension questions grounded in the transcript. Self-check only — not an official answer key."
    : "Guided comprehension questions generated without a model. Self-check against the transcript.";
  box.hidden = false;
  box.innerHTML = `<div class="comprehension-head"><strong>Questions de compréhension</strong><span class="badge">${originLabel}</span></div>
    <div class="lesson-note">${note}</div>
    ${questions.length
      ? questions.map((q, i) => comprehensionQuestionHtml(q, i, { sourceRef: data.source_ref, clipId: data.clip_id })).join("")
      : `<div class="lesson-note">No comprehension question generated for this very short clip.</div>`}`;
  box.querySelectorAll(".comprehension-q").forEach((card, i) => {
    wireComprehensionCard(card, data.clip_id, questions[i], opts);
  });
}

async function loadComprehensionQuestions(clipId, box) {
  if (!clipId || !box) return;
  const request = { clipId };
  comprehensionRequests.set(box, request);
  box.hidden = false;
  box.innerHTML = `<div class="lesson-note" role="status">Génération des questions de compréhension…</div>`;
  const reload = () => loadComprehensionQuestions(clipId, box);
  try {
    const res = await apiFetch("/api/podcasts/comprehension", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ clip_id: clipId }),
    });
    if (res.status === 409) {
      if (comprehensionRequestIsCurrent(box, request)) {
        showStaleComprehension(box.querySelector("[role='status']"), reload);
      }
      return;
    }
    if (!res.ok) throw new Error();
    const data = await res.json();
    if (comprehensionRequestIsCurrent(box, request)) {
      renderComprehensionData(box, data, {
        isCurrent: () => comprehensionRequestIsCurrent(box, request),
        onStale: reload,
      });
    }
  } catch (_) {
    if (comprehensionRequestIsCurrent(box, request)) {
      box.innerHTML = `<div class="lesson-note">Compréhension indisponible pour le moment.</div>`;
    }
  }
}


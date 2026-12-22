const $ = (id) => document.getElementById(id);
$("tab-diff").prepend($("study-tools").content);
const loginOverlay = $("login-overlay");

async function apiFetch(url, opts = {}) {
  const res = await fetch(url, {
    credentials: "same-origin",
    ...opts,
    headers: opts.headers || {},
  });
  if (res.status === 401) {
    loginOverlay.classList.remove("hidden");
    $("passphrase-input").focus();
    throw new Error("unauthorized");
  }
  if ([409,404].includes(res.status) && /^\/api\/practice\/(assist|advance|check|chat)$/.test(url)) {
    await loadPracticeHome();
  }
  return res;
}

async function recordSourceRead(contentType, contentId) {
  if (!contentId) return null;
  try {
    const res = await apiFetch("/api/content/source-read", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ content_type: contentType, content_id: contentId }),
    });
    return res.ok ? await res.json() : null;
  } catch (_) {
    return null;
  }
}

function newObservationId() {
  const bytes = crypto.getRandomValues(new Uint8Array(16));
  return [...bytes].map(b => b.toString(16).padStart(2, "0")).join("");
}
// Each pending interaction has its own storage key. A second tab saving
// another ID never rewrites this tab's entry, while a play keeps its
// start and terminal receipt together until the start is acknowledged.
const outboxPrefix = "learning:outbox:v3:";
const legacyOutboxKey = "learning:pending:v2";
const pendingObservations = new Map();
const deliveries = new WeakMap();
const outboxLifetime = 86400000;
function parseOutboxEntry(raw, id) {
  try {
    const item = JSON.parse(raw);
    if (!item || !item.data || item.data.id !== id || !(item.expires > Date.now())) return null;
    return item;
  } catch (_) { return null; }
}
function removeOutboxItem(id) {
  pendingObservations.delete(id);
  try { localStorage.removeItem(outboxPrefix + id); } catch (_) {}
}
function saveOutboxItem(item) {
  const id = item.data.id;
  pendingObservations.set(id, item);
  try {
    localStorage.setItem(outboxPrefix + id, JSON.stringify(item));
  } catch (_) {
    const oldest = [...pendingObservations.values()]
      .filter(entry => entry !== item)
      .sort((a, b) => (a.createdAt || a.expires) - (b.createdAt || b.expires));
    for (const entry of oldest) {
      pendingObservations.delete(entry.data.id);
      try { localStorage.removeItem(outboxPrefix + entry.data.id); } catch (_) {}
      try {
        localStorage.setItem(outboxPrefix + id, JSON.stringify(item));
        return;
      } catch (_) {}
    }
  }
}
function trimOutbox() {
  if (pendingObservations.size <= 32) return;
  const oldest = [...pendingObservations.values()]
    .sort((a, b) => (a.createdAt || a.expires) - (b.createdAt || b.expires));
  for (const entry of oldest.slice(0, pendingObservations.size - 32)) {
    removeOutboxItem(entry.data.id);
  }
}
function deliverObservation(item) {
  if (pendingObservations.get(item.data.id) !== item) return Promise.resolve(false);
  if (deliveries.has(item)) return deliveries.get(item);
  const task = (async () => {
    for (let hop = 0; hop < 2; hop++) {
      let payload = item.data;
      let stage = "single";
      if (item.data.kind === "audio") {
        if (!item.startAcked) {
          if (item.data.revision !== 1) return false;
          stage = "start";
        } else if (item.terminal) {
          payload = item.terminal;
          stage = "terminal";
        } else return false; // Wait for the terminal from the active player.
      }
      let res;
      try {
        res = await fetch("/api/practice/observe", {
          method: "POST", headers: { "Content-Type": "application/json" },
          keepalive: true, credentials: "same-origin", body: JSON.stringify(payload),
        });
      } catch (_) { return false; }
      if (pendingObservations.get(item.data.id) !== item) return false;
      if (res.ok) {
        if (stage === "start") {
          item.startAcked = true;
          saveOutboxItem(item);
          if (!item.terminal) return true;
          continue; // Send the queued terminal only after this acknowledgement.
        }
        removeOutboxItem(item.data.id);
        return true;
      }
      if ([400, 413].includes(res.status)) {
        // A rejected start also cancels its queued terminal; never send
        // a standalone revision 2 that the server could not bind.
        removeOutboxItem(item.data.id);
        return true;
      }
      return false;
    }
    return false;
  })();
  const tracked = task.finally(() => {
    if (deliveries.get(item) === tracked) deliveries.delete(item);
  });
  deliveries.set(item, tracked);
  return tracked;
}
async function flushAudioExposures(presentationId) {
  const matching = [...pendingObservations.values()].filter(item =>
    item.data.kind === "audio_exposure" &&
    (!presentationId || item.data.presentation_id === presentationId));
  await Promise.all(matching.map(item => deliverObservation(item)));
  return !matching.some(item => pendingObservations.has(item.data.id));
}
function retryObservations() {
  for (const [id, item] of [...pendingObservations]) {
    if (item.expires <= Date.now()) removeOutboxItem(id);
    else if (!(item.data.kind === "audio" && item.startAcked && !item.terminal)) {
      void deliverObservation(item);
    }
  }
}
function loadOutbox() {
  const keys = [];
  try {
    for (let i = 0; i < localStorage.length; i++) keys.push(localStorage.key(i));
  } catch (_) {}
  for (const key of keys) {
    if (!key || !key.startsWith(outboxPrefix)) continue;
    const id = key.slice(outboxPrefix.length);
    const item = parseOutboxEntry(localStorage.getItem(key), id);
    if (!item) {
      try { localStorage.removeItem(key); } catch (_) {}
      continue;
    }
    // The old page can no longer produce a terminal after a full load;
    // its acknowledged start is already durable on the server.
    if (item.startAcked && !item.terminal) {
      try { localStorage.removeItem(key); } catch (_) {}
      continue;
    }
    pendingObservations.set(id, item);
  }
  let legacy = [];
  try { legacy = JSON.parse(localStorage.getItem(legacyOutboxKey) || "[]"); } catch (_) {}
  if (Array.isArray(legacy)) {
    for (const old of legacy.slice(-32)) {
      const id = old?.data?.id;
      if (!id || !(old.expires > Date.now()) || pendingObservations.has(id)) continue;
      try {
        if (!localStorage.getItem(outboxPrefix + id)) {
          localStorage.setItem(outboxPrefix + id, JSON.stringify(old));
        }
        const item = parseOutboxEntry(localStorage.getItem(outboxPrefix + id), id);
        if (item) pendingObservations.set(id, item);
      } catch (_) {}
    }
  }
  try { localStorage.removeItem(legacyOutboxKey); } catch (_) {}
}
window.addEventListener("online", retryObservations);
window.addEventListener("storage", (event) => {
  const key = event.key || "";
  if (!key.startsWith(outboxPrefix)) return;
  const id = key.slice(outboxPrefix.length);
  if (event.newValue === null) {
    pendingObservations.delete(id);
    return;
  }
  const item = parseOutboxEntry(event.newValue, id);
  if (!item) {
    pendingObservations.delete(id);
    return;
  }
  if (item.startAcked && !item.terminal) {
    pendingObservations.delete(id);
    try { localStorage.removeItem(key); } catch (_) {}
    return;
  }
  pendingObservations.set(id, item);
  void deliverObservation(item);
});
loadOutbox();
function recordObservation(data) {
  const now = Date.now();
  const pending = pendingObservations.get(data.id);
  if (data.kind === "audio" && data.revision === 2) {
    if (!pending || pending.data.kind !== "audio" || pending.data.revision !== 1) return;
    // Mutate the in-flight start so its response can release this
    // terminal without racing an identity swap.
    pending.terminal = {...data};
    saveOutboxItem(pending);
    if (pending.startAcked) void deliverObservation(pending);
    return;
  }
  if (data.kind === "audio" && pending?.data.kind === "audio" && pending.data.revision === 1) {
    return;
  }
  const payload = data.kind === "audio" ? {...data} : {version: 2, ...data};
  const item = {
    expires: now + outboxLifetime,
    createdAt: pending?.createdAt || now,
    data: payload,
    ...(pending?.startAcked ? {startAcked: true} : {}),
    ...(pending?.terminal ? {terminal: pending.terminal} : {}),
  };
  saveOutboxItem(item);
  trimOutbox();
  void deliverObservation(item);
}


function escapeHtml(s) {
  return String(s)
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;")
    .replace(/'/g, "&#39;");
}


// --- Event Wiring ---

$("login-form").addEventListener("submit", async (e) => {
  e.preventDefault();
  $("login-error").textContent = "";
  const passphrase = $("passphrase-input").value;
  try {
    const res = await fetch("/api/player/login", {
      method: "POST",
      credentials: "same-origin",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ passphrase }),
    });
    if (!res.ok) {
      $("login-error").textContent = "Invalid passphrase.";
      return;
    }
    await res.json().catch(() => ({}));
    $("passphrase-input").value = "";
        await loadPracticeHome();
    if ($("view-tools").classList.contains("active") && $("more-progress")?.open) {
      await loadTutorDiff();
    }
  } catch (err) {
    $("login-error").textContent = `Login failed: ${err.message}`;
  }
});


const moreSectionLoaders = {
  "more-progress": () => loadTutorDiff(),
  "more-curriculum": () => loadCurriculumMap(),
  "more-gaps": () => loadGapsQueue(),
};
Object.entries(moreSectionLoaders).forEach(([id, load]) => {
  const details = $(id);
  if (!details) return;
  details.addEventListener("toggle", (event) => {
    if (event.target !== details) return;
    if (details.open && $("view-tools").classList.contains("active")) load();
  });
});


function bandLabelFor(qc) {
  const opt = $("band-select")?.querySelector(`option[value="${qc}"]`);
  return (opt?.textContent || String(qc || "").toUpperCase()).trim();
}

function renderBandProgress(h) {
  const qc = $("band-select").value;
  const skills = h?.skills || [];
  let bandSkills = skills.filter((s) => s.qc_level === qc);
  if (!bandSkills.length) {
    const band = h?.profile?.cefr_estimate || qc.slice(0, 2).toUpperCase();
    bandSkills = skills.filter((s) => s.cefr_band === band);
  }
  const mastered = bandSkills.filter((s) => s.verified_mastery || s.status === "mastered").length;
  $("band-progress-label").textContent = bandSkills.length
    ? (uiLang === "fr" ? `${mastered} / ${bandSkills.length} compétences maîtrisées` : `${mastered} / ${bandSkills.length} skills mastered`)
    : (uiLang === "fr" ? "Aucune compétence dans cette bande" : "No skills in this band yet");
  $("band-progress-fill").style.width = bandSkills.length
    ? `${Math.round((mastered / bandSkills.length) * 100)}%` : "0%";
}

function syncProfileControls(h) {
  const prof = h?.profile || {};
  if (prof.active_qc_level) $("band-select").value = prof.active_qc_level;
  if (prof.track_mode) $("track-mode-select").value = prof.track_mode;
  if (h?.plan_date) $("plan-date-badge").textContent = h.plan_date;
  if (prof.target_dialect) $("dialect-badge").textContent = prof.target_dialect;
  const label = bandLabelFor($("band-select").value);
  if ($("path-profile-badge")) $("path-profile-badge").textContent = label;
  if ($("ph-meta-band")) $("ph-meta-band").textContent = label;
  if ($("ph-meta-plan") && h?.plan_date) $("ph-meta-plan").textContent = h.plan_date;
  renderBandProgress(h);
}

async function updateBandSettings() {
  const res = await apiFetch("/api/curriculum/profile-band", {
    method: "PUT",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({
      active_qc_level: $("band-select").value,
      track_mode: $("track-mode-select").value,
    }),
  });
  if (!res.ok) return;
  await loadPracticeHome();
  if ($("tab-gaps").classList.contains("active")) await loadGapsQueue();
  if ($("tab-map").classList.contains("active")) await loadCurriculumMap();
}
$("band-select").addEventListener("change", updateBandSettings);
$("track-mode-select").addEventListener("change", updateBandSettings);
$("btn-close-seq").addEventListener("click", () => {
  if ($("sequence-runner").open) $("sequence-runner").close();
});
$("sequence-runner").addEventListener("close", async () => {
  if (decision?.choice === "source") endDecision(false);
  $("seq-items-list").replaceChildren();
  await loadPracticeHome();
  if ($("view-practice").classList.contains("active")) await goHome();
});


async function loadTutorDiff() {
  const res = await apiFetch("/api/speaking-notes");
  if (!res.ok) return;
  const data = await res.json();
  $("tutor-diff-pre").textContent = data.markdown || "";
}
$("btn-refresh-diff").addEventListener("click", loadTutorDiff);
$("btn-copy-diff").addEventListener("click", () => navigator.clipboard?.writeText($("tutor-diff-pre").textContent));
$("btn-download-diff").addEventListener("click", () => {
  const blob = new Blob([$("tutor-diff-pre").textContent], { type: "text/markdown" });
  const a = document.createElement("a");
  a.href = URL.createObjectURL(blob);
  a.download = "speaking-notes.md";
  a.click();
});


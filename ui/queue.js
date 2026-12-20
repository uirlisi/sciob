// The list of downloads, and the popup that explains a failure.

import { invoke } from "./tauri.js";
import { $, copyText, h } from "./dom.js";
import { ask, tell } from "./dialogs.js";
import { chooseCookies, installTool, openSetup, updateEngine } from "./setup.js";

const rows = new Map(); // job id -> { el, update, job }

const fail = (e) => tell(String(e), { kind: "error" });

// ------------------------------------------------------------------- text

function size(bytes) {
  const units = ["B", "KB", "MB", "GB"];
  let n = bytes;
  let u = 0;
  while (n >= 1000 && u < units.length - 1) {
    n /= 1024;
    u += 1;
  }
  return `${n.toFixed(n < 10 && u > 0 ? 1 : 0)} ${units[u]}`;
}

function time(seconds) {
  const s = Math.round(seconds);
  if (s < 60) return `${s} s`;
  if (s < 3600) return `${Math.floor(s / 60)} min ${s % 60} s`;
  return `${Math.floor(s / 3600)} h ${Math.floor((s % 3600) / 60)} min`;
}

function statusText(job) {
  switch (job.status) {
    case "queued":
      if (job.hold) return "Check the name, then press Download";
      return paused.has(job.source) ? "On hold" : "Waiting";
    case "running": {
      const bits = [job.phase];
      if (job.percent != null) bits.push(`${Math.floor(job.percent)}%`);
      if (job.speed) bits.push(`${size(job.speed)}/s`);
      if (job.eta) bits.push(`${time(job.eta)} left`);
      return bits.join(" · ");
    }
    case "done":
      return job.note || (job.files.length > 1 ? `Done, ${job.files.length} files` : "Done");
    case "failed": {
      const got = job.files.length ? ` (${job.files.length} finished before that)` : "";
      return `${job.diagnosis?.title ?? "Failed"}${got}`;
    }
    default:
      return "Cancelled";
  }
}

/** What Windows doesn't allow in a file name, replaced as `safe` in names.rs
 *  does. A colon at the end waits: what follows decides how it looks. */
function fixName(text) {
  return text
    .replace(/\s?:(?=\s)/g, " -")
    .replace(/:(?=\S)/g, "-")
    .replace(/[/\\|]/g, "-")
    .replace(/"/g, "'")
    .replace(/[<>?*\t\r\n]/g, "");
}

// ------------------------------------------------------------------- rows

function iconButton(glyph, label, onclick) {
  return h("button", { class: "btn btn-icon", title: label, "aria-label": label, onclick }, h("span", { class: "glyph" }, glyph));
}

function createRow(id) {
  const call = (command, args = {}) => invoke(command, { id, ...args }).catch(fail);
  const title = h("div", { class: "job-title" });
  const name = h("input", { class: "textbox job-name", spellcheck: "false", "aria-label": "File name" });
  let shown = ""; // the name as Sciob has it
  let left = false; // Escape or Enter already dealt with the edit

  const saveName = () => {
    if (name.value === shown) return false;
    shown = name.value;
    call("set_name", { name: name.value }); // comes back with the name in use
    return true;
  };
  name.addEventListener("input", () => {
    const fixed = fixName(name.value);
    if (fixed === name.value) return;
    const caret = fixed.length - fixName(name.value.slice(name.selectionStart)).length;
    name.value = fixed;
    name.setSelectionRange(caret, caret);
  });
  name.addEventListener("blur", () => {
    const saved = left || saveName();
    left = false;
    const { job } = rows.get(id) ?? {};
    if (job && !saved) update(job);
  });
  name.addEventListener("keydown", (e) => {
    if (e.key !== "Enter" && e.key !== "Escape") return;
    if (e.key === "Enter") {
      saveName();
      if (rows.get(id).job.hold) start();
    } else {
      name.value = shown;
    }
    left = true;
    name.blur();
  });

  const start = () => call("start_jobs");
  const go = h("button", { class: "btn btn-accent", onclick: start }, "Download");
  const site = h("span", { class: "badge" });
  const status = h("span", { class: "job-status" });
  const bar = h("div", { class: "progress-bar" });
  const progress = h("div", { class: "progress" }, bar);
  const why = h("button", { class: "btn", onclick: () => explain(rows.get(id).job) }, "Why?");
  const retry = iconButton("\uE72C", "Try again", () => call("retry_job", { withCookies: false }));
  const cancel = iconButton("\uE711", "Cancel", () => {
    cancel.disabled = true;
    call("cancel_job");
  });
  const reveal = iconButton("\uE838", "Show in folder", () => call("reveal_job"));
  const remove = iconButton("\uE711", "Remove from the list (files stay)", () => call("remove_job"));
  const el = h(
    "li",
    { class: "job card" },
    h("div", { class: "job-main" }, title, name, h("div", { class: "job-line" }, site, status), progress),
    h("div", { class: "job-buttons" }, go, why, retry, reveal, cancel, remove),
  );

  function update(job) {
    const position = job.index && job.count ? `${job.index} of ${job.count}: ` : "";
    title.textContent = position + (job.title || job.url);
    const about = `${job.title ? `${job.title}\n` : ""}${job.url}\nSaving to ${job.target}`;
    title.title = about;
    // One video: the title is a box to edit its file name in. Until there's
    // something to show, or to wait for, the link has to do.
    const named = !job.playlist && (job.name !== "" || job.hold);
    title.hidden = named;
    name.hidden = !named;
    name.title = `File name. The video's own title:\n${about}`;
    name.placeholder = job.titleTried ? "The video's title" : "Getting the title…";
    const editing = document.activeElement === name && name.value !== shown;
    if (!editing && name.value !== job.name) name.value = job.name;
    if (!editing) shown = job.name;
    go.hidden = !(job.hold && job.status === "queued");
    site.textContent = job.source;
    status.textContent = statusText(job);
    el.dataset.status = job.status;
    const running = job.status === "running";
    progress.hidden = !running;
    progress.classList.toggle("busy", running && job.percent == null);
    bar.style.width = `${job.percent ?? 0}%`;
    const active = running || job.status === "queued";
    cancel.hidden = !active;
    if (!active) cancel.disabled = false; // ready for a retry
    remove.hidden = active;
    why.hidden = job.status !== "failed";
    retry.hidden = job.status !== "failed" && job.status !== "cancelled";
    reveal.hidden = job.files.length === 0 && job.status !== "done";
  }
  return { el, update, job: null };
}

/** Redraw one row (progress). */
export function drawJob(job) {
  const row = rows.get(job.id);
  if (!row) return;
  row.job = job;
  row.update(job);
}

let paused = new Set();

/** Redraw the list: jobs added, removed or changed state. */
export function drawQueue(view) {
  paused = new Set(view.paused);
  const list = $("jobs");
  const ids = new Set(view.jobs.map((j) => j.id));
  for (const [id, row] of rows) {
    if (!ids.has(id)) {
      row.el.remove();
      rows.delete(id);
    }
  }
  let failed = null;
  for (const job of view.jobs) {
    if (!rows.has(job.id)) {
      const row = createRow(job.id);
      rows.set(job.id, row);
      list.append(row.el);
    }
    if (rows.get(job.id).job?.status === "running" && job.status === "failed") failed = job;
    drawJob(job);
  }
  $("empty").hidden = view.jobs.length > 0;
  $("clear").hidden = !view.jobs.some((j) => j.status === "done" || j.status === "cancelled");
  drawPaused(view);
  // One download needs no counting: its row says it all.
  $("overall").textContent = view.total > 1 ? `${view.position} of ${view.total}` : "";
  const held = view.jobs.filter((j) => j.hold && j.status === "queued").length;
  $("held").hidden = held < 2;
  $("held-text").textContent = `${held} downloads are waiting for you to check their names.`;

  // Explain a new failure, unless a window is already open: one popup at a
  // time, and the row keeps its "Why?" button.
  if (failed && !document.querySelector("dialog[open]")) explain(failed);
}

function drawPaused(view) {
  const waiting = (source) => view.jobs.filter((j) => j.source === source && j.status === "queued").length;
  $("paused").replaceChildren(
    ...view.paused
      .filter((source) => waiting(source) > 0)
      .map((source) =>
        h(
          "div",
          { class: "banner notice" },
          h("span", {}, `${source} downloads are on hold (${waiting(source)} waiting), because the next ones would fail in the same way.`),
          h("button", { class: "btn", onclick: () => invoke("resume_site", { source }).catch(fail) }, "Continue anyway"),
        ),
      ),
  );
}

$("start-all").addEventListener("click", () => invoke("start_jobs", { id: null }).catch(fail));
$("clear").addEventListener("click", () => invoke("clear_finished").catch(fail));

// ---------------------------------------------------------------- failure

const dialog = $("failure");

const retry = (job, withCookies = false) => invoke("retry_job", { id: job.id, withCookies }).catch(fail);

/** What the main button does, for each `action` from diagnose.rs. */
const ACTIONS = {
  retry: { label: "Try again", run: retry },
  retryWithCookies: { label: "Try again with cookies", run: (job) => retry(job, true) },
  cookies: {
    label: "Choose cookies file…",
    run: async (job) => {
      if (await chooseCookies(job.site)) await retry(job, true);
    },
  },
  ffmpeg: {
    label: "Install FFmpeg",
    run: async (job) => {
      if (await installTool("ffmpeg")) await retry(job);
    },
  },
  update: {
    label: "Update yt-dlp and try again",
    run: async (job) => {
      let result = await updateEngine(false);
      if (result && !result.changed) {
        const nightly = await ask(
          `yt-dlp ${result.version} is already the latest regular version.\n\nThe nightly version gets fixes first. Install it and try again?`,
          { heading: "Already up to date", yes: "Install nightly", no: "Just try again" },
        );
        if (nightly) result = await updateEngine(true);
      }
      if (result) await retry(job);
    },
  },
};

export function explain(job) {
  const d = job.diagnosis;
  if (!d || dialog.open) return;
  $("failure-title").textContent = d.title;
  $("failure-video").textContent = job.title || job.url;
  $("failure-what").textContent = d.what;
  $("failure-advice").textContent = d.advice;
  $("failure-details").open = false;
  $("failure-log").textContent = "";
  invoke("job_log", { id: job.id }).then((log) => ($("failure-log").textContent = log || "yt-dlp printed nothing."), () => {});

  const button = (label, run, accent = false) =>
    h("button", { class: accent ? "btn btn-accent" : "btn", onclick: () => (dialog.close(), run?.()) }, label);
  const main = ACTIONS[d.action];
  const buttons = [button("Close")];
  if (d.action === "cookies") buttons.unshift(button("How to export", () => openSetup({ howto: true })));
  else if (d.action !== "retry") buttons.unshift(button("Try again", () => retry(job)));
  if (main) buttons.unshift(button(main.label, () => main.run(job), true));
  $("failure-buttons").replaceChildren(...buttons);
  dialog.showModal();
  $("failure-buttons").firstElementChild.focus({ focusVisible: false });
}

$("failure-details").addEventListener("toggle", () => {
  const log = $("failure-log");
  log.scrollTop = log.scrollHeight; // the error is at the end
});
$("failure-copy").addEventListener("click", async (e) => {
  const button = e.target;
  button.textContent = (await copyText($("failure-log").textContent)) ? "Copied" : "Couldn't copy";
  setTimeout(() => (button.textContent = "Copy details"), 1500);
});

// The Setup window: yt-dlp, Deno, FFmpeg, the cookies files, the switch
// for other sites, the theme and what Sciob is.
// Also the banner on the main page when yt-dlp is missing or outdated.

import { invoke } from "./tauri.js";
import { $, h } from "./dom.js";
import { tell } from "./dialogs.js";

const dialog = $("setup");
const howtoDialog = $("howto");
let setup = null; // the last SetupView, null while the first check runs
let busy = ""; // what is being installed right now, "" = nothing
let theme = "";
let otherSites = false;
let appVersion = "";

// ---------------------------------------------------------------- actions

/** Run something slow with the buttons disabled. Undefined if it failed. */
async function whileBusy(text, work) {
  if (busy) return undefined;
  busy = text;
  draw();
  let result;
  try {
    result = await work();
  } catch (e) {
    busy = "";
    draw();
    await tell(String(e), { kind: "error" });
    return undefined;
  }
  busy = "";
  draw();
  refreshSetup();
  return result;
}

/** Show a new yt-dlp version at once; the full check takes a few seconds. */
function engineIs(version) {
  if (setup) setup = { ...setup, engine: version, engineUpdate: null };
  return version;
}

export const installEngine = () => whileBusy("Getting yt-dlp…", () => invoke("install_engine").then(engineIs));

/** Returns { version, changed }, or undefined if it failed. */
export function updateEngine(nightly) {
  return whileBusy(nightly ? "Installing the nightly version…" : "Updating yt-dlp…", async () => {
    const before = setup?.engine;
    const version = engineIs(await invoke("update_engine", { nightly }));
    return { version, changed: version !== before };
  });
}

/** True once the tool is installed. */
export async function installTool(name) {
  const label = name === "deno" ? "Deno" : "FFmpeg";
  return (await whileBusy(`Installing ${label}…`, () => invoke("install_tool", { name }).then(() => true))) ?? false;
}

/** True if a file was chosen. */
export async function chooseCookies(site) {
  try {
    const chosen = await invoke("pick_cookies", { site });
    if (chosen) await refreshSetup();
    return chosen;
  } catch (e) {
    await tell(String(e), { kind: "error" });
    return false;
  }
}

async function clearCookies(site) {
  await invoke("clear_cookies", { site }).catch((e) => tell(String(e), { kind: "error" }));
  await refreshSetup();
}

/** Apply a theme to the page ("" = follow Windows). */
export function setTheme(name) {
  theme = name;
  if (name) document.documentElement.dataset.theme = name;
  else delete document.documentElement.dataset.theme;
}

/** Note Sciob's own version, for the About row. */
export function setVersion(version) {
  appVersion = version;
}

const links = $("links");
const knownSites = links.placeholder; // ends with the names of the sites

/** Note the switch, and name the sites in the links box to match. */
export function setOtherSites(on) {
  otherSites = on;
  links.placeholder = on ? `${knownSites} and many other sites` : knownSites;
}

// ---------------------------------------------------------------- drawing

export async function refreshSetup() {
  try {
    setup = await invoke("check_setup");
  } catch (e) {
    tell(String(e), { kind: "error" });
  }
  draw();
}

const MARKS = { ok: "\uE73E", warning: "\uE7BA", error: "\uE783", none: "\uE946", help: "\uE897" };

function row(level, name, text, ...buttons) {
  return h(
    "div",
    { class: "setting" },
    h(
      "div",
      { class: "setup-item" },
      h("span", { class: `glyph mark mark-${level}`, "aria-hidden": "true" }, MARKS[level]),
      h("div", { class: "setting-text" }, h("span", {}, name), h("span", { class: "setting-desc" }, text)),
    ),
    h("div", { class: "setup-buttons" }, ...buttons),
  );
}

const button = (label, onclick, accent = false) =>
  h("button", { class: accent ? "btn btn-accent" : "btn", disabled: busy !== "", onclick }, label);

function engineRow() {
  const { engine, engineUpdate } = setup;
  if (!engine) return row("error", "yt-dlp", "Missing. Sciob can't download anything without it.", button("Get yt-dlp", installEngine, true));
  const nightly = button("Try nightly", () => updateEngine(true));
  nightly.title = "The newest fixes, less tested. Useful when a site has just changed something.";
  return engineUpdate
    ? row("warning", "yt-dlp", `Version ${engine}. Version ${engineUpdate} is available.`, nightly, button("Update", () => updateEngine(false), true))
    : row("ok", "yt-dlp", `Version ${engine}`, nightly);
}

function toolRow(name, key, version, missing) {
  return version
    ? row("ok", name, `Version ${version}`)
    : row("error", name, missing, button("Install", () => installTool(key), true));
}

function cookiesRow({ site, name, path, status }) {
  const text = path ? `${status.message}\n${path}` : status.message;
  return row(
    status.level,
    `${name} cookies`,
    text,
    path && button("Remove", () => clearCookies(site)),
    button("Choose file…", () => chooseCookies(site)),
  );
}

function howtoRow() {
  // Not button(): reading the steps is fine while something installs.
  const show = h("button", { class: "btn", onclick: () => howtoDialog.showModal() }, "Show how");
  return row("help", "Exporting a cookies file", "Step by step, for each site", show);
}

function otherSitesRow() {
  const input = h("input", {
    type: "checkbox",
    "aria-label": "Allow other sites",
    checked: otherSites,
    onchange: () => {
      setOtherSites(input.checked);
      invoke("set_options", { patch: { otherSites } }).catch((e) => tell(String(e), { kind: "error" }));
    },
  });
  const about = "Also try links to sites Sciob doesn't know. yt-dlp supports many more, but not every one will work.";
  return h(
    "div",
    { class: "setting" },
    h("div", { class: "setting-text" }, h("span", {}, "Allow other sites"), h("span", { class: "setting-desc" }, about)),
    h("label", { class: "switch" }, input, h("span", { class: "switch-track" })),
  );
}

function themeRow() {
  const select = h(
    "select",
    {
      class: "select",
      "aria-label": "Theme",
      onchange: () => {
        setTheme(select.value);
        invoke("set_theme", { theme: select.value }).catch((e) => tell(String(e), { kind: "error" }));
      },
    },
    ...[["", "Same as Windows"], ["light", "Light"], ["dark", "Dark"]].map(([value, label]) => h("option", { value }, label)),
  );
  select.value = theme;
  return h("div", { class: "setting" }, h("div", { class: "setting-text" }, "Theme"), select);
}

function aboutRow() {
  const about =
    "Downloads videos from YouTube, Facebook, X (Twitter), Rumble, BitChute and Odysee. The downloading itself is done by yt-dlp, a separate free program.";
  return h(
    "div",
    { class: "setting" },
    h(
      "div",
      { class: "setting-text" },
      h("span", {}, "About Sciob"),
      appVersion && h("span", { class: "setting-desc" }, `Version ${appVersion}`),
      h("span", { class: "setting-desc" }, about),
    ),
  );
}

function draw() {
  const rows = [];
  if (busy) rows.push(h("div", { class: "banner notice" }, h("span", { class: "spinner" }), h("span", {}, busy)));
  if (setup) {
    rows.push(
      engineRow(),
      toolRow("Deno", "deno", setup.deno, "Missing. Without it, YouTube offers fewer formats or none at all."),
      toolRow("FFmpeg", "ffmpeg", setup.ffmpeg, "Missing. It joins picture and sound and converts audio; without it, quality is limited."),
      ...setup.cookies.map(cookiesRow),
      howtoRow(),
    );
  } else {
    rows.push(h("p", { class: "muted" }, "Checking…"));
  }
  rows.push(otherSitesRow(), themeRow(), aboutRow());
  $("setup-rows").replaceChildren(...rows);

  const cookieTrouble = setup && setup.cookies.some((c) => ["warning", "error"].includes(c.status.level));
  $("setup-dot").hidden = !setup || !(!setup.engine || setup.engineUpdate || !setup.deno || !setup.ffmpeg || cookieTrouble);
  drawBanner();
}

function drawBanner() {
  const text = $("engine-text");
  const action = $("engine-action");
  const show = (message, label, onclick) => {
    text.textContent = message;
    action.textContent = label ?? "";
    action.hidden = !label;
    action.onclick = onclick ?? null;
  };
  const missing = setup && !setup.engine;
  const old = setup?.engineUpdate;
  $("engine-banner").hidden = !(busy || missing || old);
  if (busy) show(busy);
  else if (missing) show("Sciob needs yt-dlp, the program that does the downloading (about 25 MB, from GitHub).", "Get yt-dlp", installEngine);
  else if (old) show(`A newer yt-dlp is available (${old}). Old versions stop working after a while.`, "Update", () => updateEngine(false));
}

/** With `howto`, the steps for exporting cookies open on top. */
export function openSetup({ howto = false } = {}) {
  draw();
  if (!dialog.open) dialog.showModal();
  if (howto && !howtoDialog.open) howtoDialog.showModal();
  refreshSetup();
}

$("setup-btn").addEventListener("click", () => openSetup());
$("setup-close").addEventListener("click", () => dialog.close());
$("howto-close").addEventListener("click", () => howtoDialog.close());

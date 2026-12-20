// Sciob's page: the links box, the folder row, the options and start-up.
// The list of downloads is in queue.js, the Setup window in setup.js.

import { invoke, listen } from "./tauri.js";
import { $, h, plural } from "./dom.js";
import { ask, tell } from "./dialogs.js";
import { drawJob, drawQueue } from "./queue.js";
import { installEngine, refreshSetup, setOtherSites, setTheme, setVersion } from "./setup.js";

const fail = (e) => tell(String(e), { kind: "error" });

// ---------------------------------------------------------------- options

const controls = [...document.querySelectorAll("[data-opt]")];
let saving = Promise.resolve();

function value(control) {
  if (control.type === "checkbox") return control.checked;
  return control.dataset.opt === "maxHeight" ? Number(control.value) : control.value;
}

/** Show only the options that mean something for the chosen format. */
function updateOptions() {
  const option = (name) => controls.find((c) => c.dataset.opt === name);
  const audio = ["mp3", "m4a"].includes($("format").value);
  const height = Number($("quality").value);
  $("quality").disabled = audio;
  option("subtitles").disabled = audio;
  $("subs-line").hidden = audio || !option("subtitles").checked;
  $("quality-hint").hidden = $("format").value !== "mp4" || (height > 0 && height <= 1080);
}

function saveOption(control) {
  updateOptions();
  // One after another, so the last change wins.
  saving = saving.then(() => invoke("set_options", { patch: { [control.dataset.opt]: value(control) } })).catch(fail);
}

for (const control of controls) {
  // Text boxes save while typing; everything else when picked.
  const isText = control.tagName === "INPUT" && control.type !== "checkbox";
  control.addEventListener(isText ? "input" : "change", () => saveOption(control));
}

function showOptions(options) {
  for (const control of controls) {
    const v = options[control.dataset.opt];
    if (control.type === "checkbox") control.checked = v;
    else control.value = String(v);
  }
  $("advanced").open = options.extra !== "";
  updateOptions();
}

// ---------------------------------------------------------------- folders

const menu = $("folders");
const targetBtn = $("target");
let folders;

function showFolders(view) {
  if (!view) return; // the picker was cancelled
  folders = view;
  const { path, exists } = view.target;
  $("target-path").textContent = path;
  targetBtn.title = exists ? path : `${path}\nThis folder doesn't exist now. Sciob will try to create it.`;
  targetBtn.classList.toggle("missing", !exists);
  const star = $("favorite");
  star.setAttribute("aria-pressed", String(view.isFavorite));
  star.title = view.isFavorite ? "Remove from favorites" : "Add to favorites";
  star.setAttribute("aria-label", star.title);
  star.firstElementChild.textContent = view.isFavorite ? "\uE735" : "\uE734";
}

function closeMenu() {
  menu.hidden = true;
  targetBtn.setAttribute("aria-expanded", "false");
}

function folderRow({ path, exists }) {
  const current = path.toLowerCase() === folders.target.path.toLowerCase();
  return h(
    "div",
    { class: "folder-row" },
    h(
      "button",
      {
        class: "menu-item",
        role: "menuitemradio",
        "aria-checked": String(current),
        disabled: !exists,
        title: exists ? path : `${path}\nNot found. Is its drive connected?`,
        onclick: () => {
          closeMenu();
          invoke("set_target", { path }).then(showFolders, fail);
        },
      },
      h("span", { class: "folder-path" }, path),
      !exists && h("span", { class: "muted" }, "not found"),
    ),
    h(
      "button",
      {
        class: "btn-quiet",
        title: "Remove from this list (the folder stays)",
        "aria-label": `Remove ${path} from this list`,
        onclick: () => invoke("forget_folder", { path }).then((view) => (showFolders(view), openMenu()), fail),
      },
      h("span", { class: "glyph small" }, "\uE711"),
    ),
  );
}

function openMenu() {
  const { favorites, recents } = folders;
  menu.replaceChildren();
  const group = (name, list) => list.length && menu.append(h("div", { class: "menu-header" }, name), ...list.map(folderRow));
  group("Favorites", favorites);
  if (favorites.length && recents.length) menu.append(h("div", { class: "menu-separator" }));
  group("Recent", recents);
  if (!favorites.length && !recents.length) {
    menu.append(h("div", { class: "menu-header" }, "Folders you use or star will be listed here."));
  }
  const box = targetBtn.getBoundingClientRect();
  menu.style.left = `${box.left}px`;
  menu.style.top = `${box.bottom + 4}px`;
  menu.style.width = `${box.width}px`;
  menu.hidden = false;
  targetBtn.setAttribute("aria-expanded", "true");
  menu.querySelector("button:not(:disabled)")?.focus({ focusVisible: false });
}

targetBtn.addEventListener("click", () => (menu.hidden ? openMenu() : closeMenu()));
document.addEventListener("pointerdown", (e) => {
  if (!menu.hidden && !menu.contains(e.target) && !targetBtn.contains(e.target)) closeMenu();
});
window.addEventListener("resize", closeMenu);
menu.addEventListener("keydown", (e) => {
  if (e.key === "Escape") {
    closeMenu();
    targetBtn.focus();
  } else if (e.key === "ArrowDown" || e.key === "ArrowUp") {
    const items = [...menu.querySelectorAll(".menu-item:not(:disabled)")];
    const at = items.indexOf(document.activeElement);
    items[(at + (e.key === "ArrowDown" ? 1 : -1) + items.length) % items.length]?.focus();
    e.preventDefault();
  }
});
$("favorite").addEventListener("click", () => invoke("toggle_favorite").then(showFolders, fail));
$("browse").addEventListener("click", async (e) => {
  e.target.disabled = true; // one picker at a time
  await invoke("pick_target").then(showFolders, fail);
  e.target.disabled = false;
});
$("open").addEventListener("click", () => invoke("open_target").catch(fail));

// ------------------------------------------------------------------ links

const links = $("links");
const rejects = $("rejects");

function showRejects(items) {
  rejects.replaceChildren(...items.map((item) => h("li", {}, item.text && h("b", {}, item.text), " ", item.reason)));
  rejects.hidden = items.length === 0;
}

async function download() {
  if (!links.value.trim()) {
    links.focus();
    return;
  }
  await saving; // an option ticked just now counts
  let result;
  try {
    result = await invoke("add_links", { text: links.value });
  } catch (e) {
    return fail(e);
  }
  // Leave what couldn't be used in the box, so it can be corrected.
  links.value = result.rejected.map((r) => r.text).join("\n");
  const notes = [...result.rejected];
  if (result.repeats) notes.push({ text: "", reason: `${plural(result.repeats, "link")} already in the list.` });
  showRejects(notes);
  if (result.added) {
    invoke("init").then((view) => showFolders(view.folders), fail); // the recent list changed
    if (result.needsEngine) offerEngine();
  }
}

/** Nothing can download without yt-dlp: ask once, the banner stays. */
async function offerEngine() {
  const yes = await ask(
    "Sciob uses the free program yt-dlp to download videos. It isn't here yet.\n\nGet it from its official page on GitHub? It's about 25 MB, and your download starts right after.",
    { heading: "One thing is missing", yes: "Get yt-dlp", no: "Not now" },
  );
  if (yes) installEngine();
}

$("download").addEventListener("click", download);
links.addEventListener("input", () => showRejects([]));
links.addEventListener("keydown", (e) => {
  if (e.key === "Enter" && e.ctrlKey) {
    e.preventDefault();
    download();
  }
});

// --------------------------------------------------------------- start-up

listen("queue", (e) => drawQueue(e.payload));
listen("job", (e) => drawJob(e.payload));
listen("confirm-close", async () => {
  const yes = await ask("Downloads haven't finished. Cancel them and close Sciob?", {
    warning: true,
    heading: "Close Sciob?",
    yes: "Cancel downloads and close",
    no: "Keep going",
    defaultNo: true,
  });
  if (yes) invoke("quit");
});

try {
  const view = await invoke("init");
  setTheme(view.theme);
  setVersion(view.version);
  showOptions(view.options);
  setOtherSites(view.options.otherSites);
  showFolders(view.folders);
  drawQueue(view.queue);
} catch (e) {
  fail(e);
}
links.focus();
requestAnimationFrame(() => requestAnimationFrame(() => invoke("show_window")));
refreshSetup();

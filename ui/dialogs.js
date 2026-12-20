// In-app message boxes (Fluent "content dialogs"), as promises.
//
//   if (await ask("Delete it?", { warning: true, defaultNo: true })) ...
//   await tell("Done.");

const dialog = document.getElementById("message-dialog");
const title = document.getElementById("message-title");
const text = document.getElementById("message-text");
const buttons = document.getElementById("message-buttons");

const APP_NAME = "Sciob";
const ICONS = { warning: "⚠", error: "⛔", info: "ℹ", question: "?" };

// One dialog at a time: later calls wait for earlier ones.
let queue = Promise.resolve();

function show(message, { kind = "info", heading, choices, defaultValue, cancelValue }) {
  const run = () =>
    new Promise((resolve) => {
      title.replaceChildren();
      const icon = document.createElement("span");
      icon.className = `icon ${kind}`;
      icon.textContent = ICONS[kind] ?? "";
      icon.setAttribute("aria-hidden", "true");
      title.append(icon, heading);
      text.textContent = message;

      buttons.replaceChildren();
      let defaultButton;
      for (const choice of choices) {
        const b = document.createElement("button");
        b.className = "btn" + (choice.value === defaultValue ? " btn-accent" : "");
        b.textContent = choice.label;
        b.addEventListener("click", () => dialog.close(String(choice.value)));
        buttons.append(b);
        if (choice.value === defaultValue) defaultButton = b;
      }
      dialog.returnValue = String(cancelValue);
      dialog.addEventListener(
        "close",
        () => resolve(choices.find((c) => String(c.value) === dialog.returnValue)?.value ?? cancelValue),
        { once: true },
      );
      dialog.showModal();
      defaultButton?.focus(); // Enter picks the default, Esc cancels
    });
  queue = queue.then(run, run);
  return queue;
}

/** A yes/no question. Resolves to true for Yes (or the `yes` label). */
export function ask(message, { warning = false, defaultNo = false, heading, yes = "Yes", no = "No" } = {}) {
  return show(message, {
    kind: warning ? "warning" : "question",
    heading: heading ?? (warning ? "Are you sure?" : APP_NAME),
    choices: [
      { label: yes, value: true },
      { label: no, value: false },
    ],
    defaultValue: !defaultNo,
    cancelValue: false,
  });
}

/** A message with an OK button. `kind` is "info", "warning" or "error". */
export function tell(message, { kind = "info", heading } = {}) {
  return show(message, {
    kind,
    heading: heading ?? (kind === "error" ? "Something went wrong" : APP_NAME),
    choices: [{ label: "OK", value: true }],
    defaultValue: true,
    cancelValue: true,
  });
}

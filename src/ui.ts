/** Small building blocks: elements, menus, dialogs and messages. */

import { icon } from "./icons";

export const $ = <T extends HTMLElement = HTMLElement>(id: string) => document.getElementById(id) as T;

type Child = Node | string | null | false | undefined;
type Props = { [key: string]: unknown };

export function h<K extends keyof HTMLElementTagNameMap>(tag: K, props: Props = {}, ...children: Child[]): HTMLElementTagNameMap[K] {
  const el = document.createElement(tag);
  for (const [k, v] of Object.entries(props)) {
    if (k.startsWith("on")) el.addEventListener(k.slice(2), v as EventListener);
    else if (k === "class") el.className = String(v);
    else if (k in el && k !== "list") (el as unknown as Props)[k] = v;
    else if (v !== undefined && v !== false) el.setAttribute(k, String(v));
  }
  el.append(...children.filter((c): c is Node | string => !!c));
  return el;
}

/** Returns the focus after a menu or dialog, or to the sheet if what had it is gone. */
function giveBack(el: HTMLElement | null) {
  const to = el?.isConnected && el !== document.body ? el : $("cell");
  to.focus({ preventScroll: true });
}

// --- menus ---

export type Item =
  | { label: string; icon?: string; keys?: string; run: () => void; off?: boolean; checked?: boolean }
  | { custom: (close: () => void) => HTMLElement }
  | { heading: string }
  | "-";

let closeOpen: (() => void) | null = null;

export function menu(at: HTMLElement | { x: number; y: number }, items: Item[]) {
  const again = closeOpen && at instanceof HTMLElement && at.getAttribute("aria-expanded") === "true";
  closeOpen?.();
  if (again) return;
  const before = document.activeElement as HTMLElement | null;
  const box = h("div", { class: "menu pop", role: "menu" });
  const close = (focus = true) => {
    if (closeOpen !== shut) return;
    closeOpen = null;
    box.remove();
    if (at instanceof HTMLElement) at.removeAttribute("aria-expanded");
    removeEventListener("pointerdown", outside, true);
    removeEventListener("blur", shut);
    if (focus) giveBack(before);
  };
  const shut = () => close();
  const outside = (e: Event) => {
    if (box.contains(e.target as Node)) return;
    // A click on the button that opened the menu is handled by the button itself.
    if (at instanceof HTMLElement && at.contains(e.target as Node)) return;
    close(false);
  };
  for (const it of items) {
    if (it === "-") box.append(h("hr"));
    else if ("heading" in it) box.append(h("div", { class: "menu-head" }, it.heading));
    else if ("custom" in it) box.append(it.custom(shut));
    else {
      const b = h(
        "button",
        { role: it.checked === undefined ? "menuitem" : "menuitemradio", "aria-checked": it.checked, disabled: !!it.off, tabIndex: -1 },
        h("span", { class: "menu-icon" }, it.checked ? icon("check") : it.icon ? icon(it.icon) : null),
        h("span", { class: "menu-label" }, it.label),
        it.keys && h("kbd", {}, it.keys),
      );
      b.addEventListener("click", () => {
        close();
        it.run();
      });
      box.append(b);
    }
  }
  box.addEventListener("keydown", (e) => {
    const all = [...box.querySelectorAll<HTMLElement>("button:not(:disabled), input")];
    const i = all.indexOf(document.activeElement as HTMLElement);
    if (e.key === "ArrowDown") all[(i + 1) % all.length]?.focus();
    else if (e.key === "ArrowUp") all[(i - 1 + all.length) % all.length]?.focus();
    else if (e.key === "Escape" || e.key === "Tab") close();
    else return;
    e.preventDefault();
    e.stopPropagation();
  });
  document.body.append(box);
  const r = at instanceof HTMLElement ? at.getBoundingClientRect() : { left: at.x, bottom: at.y, top: at.y };
  const x = Math.min(r.left, innerWidth - box.offsetWidth - 6);
  const y = r.bottom + box.offsetHeight + 6 < innerHeight ? r.bottom + 2 : Math.max(6, r.top - box.offsetHeight - 2);
  box.style.left = `${Math.max(6, x)}px`;
  box.style.top = `${y}px`;
  if (at instanceof HTMLElement) at.setAttribute("aria-expanded", "true");
  closeOpen = shut;
  addEventListener("pointerdown", outside, true);
  addEventListener("blur", shut);
  box.querySelector<HTMLElement>("button:not(:disabled)")?.focus({ preventScroll: true });
}

// --- dialogs ---

/** Shows a dialog and resolves with the value of the button used, or null if it was dismissed. */
export function dialog(title: string, body: Child[], buttons: { label: string; value: string; main?: boolean }[], wide = false): Promise<string | null> {
  return new Promise((done) => {
    const before = document.activeElement as HTMLElement | null;
    const form = h(
      "form",
      { method: "dialog" },
      h("h2", {}, title),
      h("div", { class: "dialog-body" }, ...body),
      h(
        "div",
        { class: "dialog-buttons" },
        ...buttons.map((b) => h("button", { value: b.value, type: "submit", class: b.main ? "main" : "" }, b.label)),
      ),
    );
    const d = h("dialog", { class: wide ? "wide" : "" }, form);
    // Enter in a text field uses the main button, not simply the first one.
    form.addEventListener("keydown", (e) => {
      if (e.key !== "Enter" || !(e.target instanceof HTMLInputElement)) return;
      e.preventDefault();
      form.querySelector<HTMLButtonElement>("button.main")?.click();
    });
    d.addEventListener("close", () => {
      const v = d.returnValue;
      d.remove();
      giveBack(before);
      done(v || null);
    });
    document.body.append(d);
    d.showModal();
    (d.querySelector<HTMLElement>("input, select") ?? d.querySelector<HTMLElement>("button.main"))?.focus();
    d.querySelector<HTMLInputElement>("input[type=text]")?.select();
  });
}

export async function problem(message: unknown, title = "That didn't work") {
  await dialog(title, [h("p", {}, String(message).replace(/^Error: /, ""))], [{ label: "OK", value: "ok", main: true }]);
}

export async function ask(title: string, label: string, value = "", ok = "OK"): Promise<string | null> {
  const input = h("input", { type: "text", value, spellcheck: false, autocomplete: "off" });
  const r = await dialog(title, [h("label", {}, label, input)], [{ label: "Cancel", value: "" }, { label: ok, value: "ok", main: true }]);
  return r === "ok" ? input.value : null;
}

export async function confirm(title: string, text: string, ok: string): Promise<boolean> {
  return (await dialog(title, [h("p", {}, text)], [{ label: "Cancel", value: "" }, { label: ok, value: "ok", main: true }])) === "ok";
}

let toastTimer = 0;
export function toast(text: string) {
  const t = $("toast");
  t.textContent = text;
  t.hidden = false;
  clearTimeout(toastTimer);
  toastTimer = window.setTimeout(() => (t.hidden = true), 3500);
}

export function notice(text: string, actions: { label: string; run: () => void }[] = []) {
  const n = $("notice");
  n.replaceChildren(
    h("span", {}, text),
    ...actions.map((a) =>
      h("button", { onclick: () => ((n.hidden = true), a.run()) }, a.label),
    ),
    h("button", { class: "x", "aria-label": "Dismiss", title: "Dismiss", onclick: () => (n.hidden = true) }, icon("close", 12)),
  );
  n.hidden = false;
}

export function when(ms: number): string {
  const d = new Date(ms);
  const time = d.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
  const day = (x: Date) => new Date(x.getFullYear(), x.getMonth(), x.getDate()).getTime();
  const ago = Math.round((day(new Date()) - day(d)) / 86400000);
  if (ago === 0) return `Today ${time}`;
  if (ago === 1) return `Yesterday ${time}`;
  return `${d.toLocaleDateString([], { day: "numeric", month: "short", year: "numeric" })} ${time}`;
}

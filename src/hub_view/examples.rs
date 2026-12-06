// Example projects.
use std::path::{Path, PathBuf};

use egui::{Align2, Color32, CornerRadius, FontId, Sense, Stroke, StrokeKind, Vec2};

use crate::modules::storage::Language;
use crate::modules::theme::icons::{self, Icon};
use crate::modules::theme::palette;

/// A bundled example project.
pub struct Example {
    pub id: &'static str,
    pub title: &'static str,
    pub subtitle: &'static str,
    pub files: &'static [(&'static str, &'static str)],
    pub main: &'static str,
}

const BUTTON_HTML: &str = r##"<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8" />
  <meta name="viewport" content="width=device-width, initial-scale=1" />
  <title>Button &amp; Counter</title>
  <link rel="stylesheet" href="style.css" />
  <style>
    /* Modal fallback for previews without the alert bridge. */
    .nodcode-modal { position: fixed; inset: 0; display: none; align-items: center; justify-content: center; background: rgba(0, 0, 0, 0.55); }
    .nodcode-modal.open { display: flex; }
    .nodcode-modal .sheet { min-width: 260px; padding: 22px; border-radius: 24px; background: #1e1f20; color: #e3e3e3; box-shadow: 0 24px 64px rgba(0, 0, 0, 0.5); }
    .nodcode-modal h2 { margin: 0 0 8px; font-size: 17px; font-weight: 600; }
    .nodcode-modal p { margin: 0 0 18px; color: #9aa0a6; font-size: 13px; }
    .nodcode-modal button { border: 0; border-radius: 999px; padding: 9px 18px; background: #a8c7fa; color: #00325a; font-weight: 600; cursor: pointer; }
  </style>
</head>
<body>
  <main class="stage">
    <section class="card">
      <p class="eyebrow">NodCode</p>
      <h1>Button &amp; Counter</h1>
      <p class="hint">Press the pill to fire an alert and count the taps.</p>
      <div class="row">
        <button id="press" class="pill" type="button">Press me</button>
        <span id="count" class="count">0</span>
      </div>
    </section>
  </main>
  <div id="fallback" class="nodcode-modal" role="dialog" aria-modal="true">
    <div class="sheet">
      <h2>Button Clicked</h2>
      <p>Native alert is not available in this preview.</p>
      <button id="fallback-close" type="button">Close</button>
    </div>
  </div>
  <script src="app.js"></script>
</body>
</html>
"##;

const BUTTON_CSS: &str = r##":root {
  color-scheme: dark;
  --bg: #131314;
  --card: #1e1f20;
  --tile: #282a2c;
  --accent: #a8c7fa;
  --on-accent: #00325a;
  --text: #e3e3e3;
  --muted: #9aa0a6;
  --dim: #6e7277;
}

* { box-sizing: border-box; }

html, body { height: 100%; }

body {
  margin: 0;
  display: grid;
  place-items: center;
  background: radial-gradient(1120px 680px at 72% -12%, #1b2a3d 0%, var(--bg) 58%);
  color: var(--text);
  font-family: system-ui, -apple-system, "Segoe UI", Roboto, sans-serif;
}

.stage { width: min(560px, 90vw); }

.card {
  padding: 38px;
  border-radius: 28px;
  background: var(--card);
  box-shadow: 0 26px 70px rgba(0, 0, 0, 0.38);
}

.eyebrow {
  margin: 0 0 10px;
  color: var(--muted);
  font-size: 11px;
  letter-spacing: 0.14em;
  text-transform: uppercase;
}

h1 {
  margin: 0;
  font-size: 31px;
  font-weight: 600;
  letter-spacing: -0.02em;
}

.hint {
  margin: 10px 0 30px;
  color: var(--muted);
  font-size: 14px;
  line-height: 1.55;
}

.row { display: flex; align-items: center; gap: 20px; }

.pill {
  border: 0;
  border-radius: 999px;
  padding: 12px 26px;
  background: var(--accent);
  color: var(--on-accent);
  font-size: 14px;
  font-weight: 600;
  cursor: pointer;
  transition: transform 0.15s ease, filter 0.15s ease;
}

.pill:hover { filter: brightness(1.06); }
.pill:active { transform: scale(0.97); }

.count {
  font-size: 36px;
  font-weight: 600;
  font-variant-numeric: tabular-nums;
}
"##;

const BUTTON_JS: &str = r##"const button = document.getElementById("press");
const output = document.getElementById("count");
const fallback = document.getElementById("fallback");

let count = 0;

function formatNumber(value) {
  return String(value).replace(/\B(?=(\d{3})+(?!\d))/g, " ");
}

function notify(message) {
  // The runner bridge replaces alert() with its own NodCode overlay.
  if (typeof window.alert === "function") {
    alert(message);
    return;
  }
  if (fallback) {
    fallback.querySelector("h2").textContent = message;
    fallback.classList.add("open");
  }
}

button.addEventListener("click", () => {
  notify("Button Clicked");
  count += 1;
  output.textContent = formatNumber(count);
});

const close = document.getElementById("fallback-close");
if (close) {
  close.addEventListener("click", () => fallback.classList.remove("open"));
}
"##;

const GRADIENT_HTML: &str = r##"<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8" />
  <meta name="viewport" content="width=device-width, initial-scale=1" />
  <title>Gradient Card</title>
  <link rel="stylesheet" href="style.css" />
  <style>
    /* Modal fallback styling kept for the shared preview shell. */
    .nodcode-modal { position: fixed; inset: 0; display: none; align-items: center; justify-content: center; background: rgba(0, 0, 0, 0.55); }
    .nodcode-modal.open { display: flex; }
    .nodcode-modal .sheet { padding: 22px; border-radius: 24px; background: #1e1f20; color: #e3e3e3; }
  </style>
</head>
<body>
  <main class="stage">
    <article class="gradient-card">
      <span class="glow glow-one"></span>
      <span class="glow glow-two"></span>
      <div class="content">
        <p class="eyebrow">CSS only</p>
        <h1>Gradient Card</h1>
        <p class="body">Layered radial gradients, soft depth and a pill accent. No JavaScript required.</p>
        <span class="chip">NodCode</span>
      </div>
    </article>
  </main>
</body>
</html>
"##;

const GRADIENT_CSS: &str = r##":root {
  color-scheme: dark;
  --bg: #131314;
  --card: #1e1f20;
  --text: #e3e3e3;
  --muted: #9aa0a6;
  --accent: #a8c7fa;
}

* { box-sizing: border-box; }

html, body { height: 100%; }

body {
  margin: 0;
  display: grid;
  place-items: center;
  background: var(--bg);
  color: var(--text);
  font-family: system-ui, -apple-system, "Segoe UI", Roboto, sans-serif;
}

.stage { width: min(520px, 90vw); }

.gradient-card {
  position: relative;
  overflow: hidden;
  min-height: 340px;
  padding: 42px;
  border-radius: 32px;
  background:
    radial-gradient(120% 130% at 12% 8%, rgba(168, 199, 250, 0.85) 0%, rgba(168, 199, 250, 0) 46%),
    radial-gradient(110% 120% at 88% 18%, rgba(242, 139, 130, 0.72) 0%, rgba(242, 139, 130, 0) 52%),
    radial-gradient(130% 120% at 70% 96%, rgba(129, 201, 149, 0.68) 0%, rgba(129, 201, 149, 0) 56%),
    linear-gradient(150deg, #10233c 0%, #171a20 48%, #2a1a22 100%);
  box-shadow: 0 30px 80px rgba(0, 0, 0, 0.45);
}

.glow {
  position: absolute;
  border-radius: 50%;
  filter: blur(28px);
  opacity: 0.7;
  pointer-events: none;
}

.glow-one {
  width: 220px;
  height: 220px;
  top: -70px;
  right: -40px;
  background: #a8c7fa;
}

.glow-two {
  width: 180px;
  height: 180px;
  bottom: -60px;
  left: -30px;
  background: #f28b82;
}

.content { position: relative; z-index: 1; max-width: 320px; }

.eyebrow {
  margin: 0 0 12px;
  font-size: 11px;
  letter-spacing: 0.16em;
  text-transform: uppercase;
  color: rgba(227, 227, 227, 0.72);
}

h1 {
  margin: 0;
  font-size: 38px;
  font-weight: 650;
  letter-spacing: -0.03em;
}

.body {
  margin: 14px 0 28px;
  font-size: 14px;
  line-height: 1.6;
  color: rgba(227, 227, 227, 0.78);
}

.chip {
  display: inline-block;
  padding: 8px 18px;
  border-radius: 999px;
  background: rgba(19, 19, 20, 0.34);
  color: #ffffff;
  font-size: 12px;
  font-weight: 600;
  backdrop-filter: blur(10px);
}
"##;

const MULTI_HTML: &str = r##"<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8" />
  <meta name="viewport" content="width=device-width, initial-scale=1" />
  <title>Multi-file App</title>
  <link rel="stylesheet" href="style.css" />
  <style>
    /* Modal fallback for previews without the alert bridge. */
    .nodcode-modal { position: fixed; inset: 0; display: none; align-items: center; justify-content: center; background: rgba(0, 0, 0, 0.55); }
    .nodcode-modal.open { display: flex; }
    .nodcode-modal .sheet { min-width: 260px; padding: 22px; border-radius: 24px; background: #1e1f20; color: #e3e3e3; box-shadow: 0 24px 64px rgba(0, 0, 0, 0.5); }
    .nodcode-modal h2 { margin: 0 0 8px; font-size: 17px; font-weight: 600; }
    .nodcode-modal p { margin: 0 0 18px; color: #9aa0a6; font-size: 13px; }
    .nodcode-modal button { border: 0; border-radius: 999px; padding: 9px 18px; background: #a8c7fa; color: #00325a; font-weight: 600; cursor: pointer; }
  </style>
</head>
<body>
  <main class="app">
    <header class="top">
      <div>
        <p class="eyebrow">Multi-file</p>
        <h1>Tasks</h1>
      </div>
      <p id="status" class="status">0 open</p>
    </header>

    <form id="form" class="composer" autocomplete="off">
      <input id="task" class="input" type="text" placeholder="New task" aria-label="New task" />
      <button class="pill" type="submit">Add</button>
    </form>

    <ul id="list" class="list"></ul>

    <footer class="actions">
      <button id="accent" class="pill ghost" type="button">Shift accent</button>
      <button id="clear" class="pill ghost" type="button">Clear</button>
    </footer>
  </main>

  <div id="fallback" class="nodcode-modal" role="dialog" aria-modal="true">
    <div class="sheet">
      <h2>Tasks cleared</h2>
      <p>Native alert is not available in this preview.</p>
      <button id="fallback-close" type="button">Close</button>
    </div>
  </div>

  <script src="app.js"></script>
</body>
</html>
"##;

const MULTI_CSS: &str = r##":root {
  color-scheme: dark;
  --bg: #131314;
  --card: #1e1f20;
  --tile: #282a2c;
  --accent: #a8c7fa;
  --on-accent: #00325a;
  --text: #e3e3e3;
  --muted: #9aa0a6;
  --dim: #6e7277;
}

* { box-sizing: border-box; }

html, body { height: 100%; }

body {
  margin: 0;
  display: grid;
  place-items: center;
  background:
    radial-gradient(900px 600px at 20% -10%, rgba(0, 74, 119, 0.45) 0%, rgba(19, 19, 20, 0) 60%),
    var(--bg);
  color: var(--text);
  font-family: system-ui, -apple-system, "Segoe UI", Roboto, sans-serif;
}

.app {
  width: min(540px, 92vw);
  padding: 30px;
  border-radius: 30px;
  background: var(--card);
  box-shadow: 0 26px 70px rgba(0, 0, 0, 0.4);
}

.top {
  display: flex;
  align-items: flex-end;
  justify-content: space-between;
  gap: 16px;
  margin-bottom: 22px;
}

.eyebrow {
  margin: 0 0 8px;
  color: var(--muted);
  font-size: 11px;
  letter-spacing: 0.14em;
  text-transform: uppercase;
}

h1 {
  margin: 0;
  font-size: 30px;
  font-weight: 600;
  letter-spacing: -0.02em;
}

.status {
  margin: 0;
  color: var(--muted);
  font-size: 12px;
  font-variant-numeric: tabular-nums;
}

.composer {
  display: flex;
  gap: 10px;
  margin-bottom: 18px;
}

.input {
  flex: 1;
  min-width: 0;
  border: 1px solid rgba(255, 255, 255, 0.07);
  border-radius: 999px;
  padding: 12px 18px;
  background: var(--tile);
  color: var(--text);
  font: inherit;
  font-size: 14px;
  outline: none;
}

.input::placeholder { color: var(--dim); }
.input:focus { border-color: rgba(168, 199, 250, 0.5); }

.pill {
  border: 0;
  border-radius: 999px;
  padding: 12px 22px;
  background: var(--accent);
  color: var(--on-accent);
  font-size: 13px;
  font-weight: 600;
  cursor: pointer;
  transition: filter 0.15s ease, transform 0.15s ease;
}

.pill:hover { filter: brightness(1.06); }
.pill:active { transform: scale(0.97); }

.pill.ghost {
  background: var(--tile);
  color: var(--text);
  font-weight: 500;
}

.list {
  display: flex;
  flex-direction: column;
  gap: 8px;
  margin: 0 0 20px;
  padding: 0;
  list-style: none;
  min-height: 64px;
}

.task {
  display: flex;
  align-items: center;
  gap: 12px;
  padding: 13px 16px;
  border-radius: 16px;
  background: var(--tile);
  cursor: pointer;
  transition: background 0.15s ease, opacity 0.15s ease;
}

.task:hover { background: #313538; }

.task .marker {
  width: 10px;
  height: 10px;
  border-radius: 50%;
  background: var(--accent);
  flex: none;
}

.task .label { flex: 1; font-size: 14px; }

.task.done { opacity: 0.5; }
.task.done .label { text-decoration: line-through; }
.task.done .marker { background: var(--dim); }

.empty {
  padding: 18px 4px;
  color: var(--dim);
  font-size: 13px;
}

.actions {
  display: flex;
  justify-content: flex-end;
  gap: 10px;
}
"##;

const MULTI_JS: &str = r##"const form = document.getElementById("form");
const input = document.getElementById("task");
const list = document.getElementById("list");
const status = document.getElementById("status");
const accentButton = document.getElementById("accent");
const clearButton = document.getElementById("clear");
const fallback = document.getElementById("fallback");

const accents = ["#a8c7fa", "#f28b82", "#81c995", "#fdd663", "#c58af9"];
let accentIndex = 0;
let tasks = [
  { text: "Try the counter example", done: false },
  { text: "Inspect the live console", done: false }
];

function formatNumber(value) {
  return String(value).replace(/\B(?=(\d{3})+(?!\d))/g, " ");
}

function notify(message) {
  // The runner bridge replaces alert() with its own NodCode overlay.
  if (typeof window.alert === "function") {
    alert(message);
    return;
  }
  if (fallback) {
    fallback.querySelector("h2").textContent = message;
    fallback.classList.add("open");
  }
}

function render() {
  list.innerHTML = "";
  if (tasks.length === 0) {
    const empty = document.createElement("li");
    empty.className = "empty";
    empty.textContent = "Nothing here yet.";
    list.appendChild(empty);
  }

  tasks.forEach((task, index) => {
    const item = document.createElement("li");
    item.className = "task" + (task.done ? " done" : "");
    item.dataset.index = String(index);

    const marker = document.createElement("span");
    marker.className = "marker";

    const label = document.createElement("span");
    label.className = "label";
    label.textContent = task.text;

    item.append(marker, label);
    item.addEventListener("click", () => toggle(index));
    list.appendChild(item);
  });

  const open = tasks.filter((task) => !task.done).length;
  status.textContent = formatNumber(open) + " open";
}

function addTask(text) {
  const value = text.trim();
  if (!value) {
    console.warn("Ignored an empty task");
    return;
  }
  tasks.push({ text: value, done: false });
  console.log("Added task:", value);
  render();
}

function toggle(index) {
  tasks[index].done = !tasks[index].done;
  console.log("Toggled task:", tasks[index].text, tasks[index].done ? "done" : "open");
  render();
}

form.addEventListener("submit", (event) => {
  event.preventDefault();
  addTask(input.value);
  input.value = "";
  input.focus();
});

accentButton.addEventListener("click", () => {
  accentIndex = (accentIndex + 1) % accents.length;
  document.documentElement.style.setProperty("--accent", accents[accentIndex]);
  console.info("Accent switched to", accents[accentIndex]);
});

clearButton.addEventListener("click", () => {
  if (tasks.length === 0) {
    console.warn("There is nothing to clear");
    return;
  }
  tasks = [];
  console.info("All tasks cleared");
  render();
  notify("Tasks cleared");
});

const close = document.getElementById("fallback-close");
if (close) {
  close.addEventListener("click", () => fallback.classList.remove("open"));
}

render();
"##;

const CALC_HTML: &str = r##"<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8" />
  <meta name="viewport" content="width=device-width, initial-scale=1" />
  <title>Calculator</title>
  <link rel="stylesheet" href="style.css" />
</head>
<body>
  <main class="stage">
    <section class="card">
      <header class="head">
        <p class="eyebrow">NodCode</p>
        <h1>Calculator</h1>
      </header>

      <div class="screen">
        <p id="history" class="history">No history yet</p>
        <p id="expression" class="expression">&nbsp;</p>
        <output id="display" class="display" aria-live="polite">0</output>
      </div>

      <div class="keys" role="group" aria-label="Calculator keypad">
        <button class="key fn" type="button" data-action="clear">AC</button>
        <button class="key fn" type="button" data-action="delete">DEL</button>
        <button class="key fn" type="button" data-action="percent">%</button>
        <button class="key op" type="button" data-operator="/">/</button>

        <button class="key" type="button" data-digit="7">7</button>
        <button class="key" type="button" data-digit="8">8</button>
        <button class="key" type="button" data-digit="9">9</button>
        <button class="key op" type="button" data-operator="*">*</button>

        <button class="key" type="button" data-digit="4">4</button>
        <button class="key" type="button" data-digit="5">5</button>
        <button class="key" type="button" data-digit="6">6</button>
        <button class="key op" type="button" data-operator="-">-</button>

        <button class="key" type="button" data-digit="1">1</button>
        <button class="key" type="button" data-digit="2">2</button>
        <button class="key" type="button" data-digit="3">3</button>
        <button class="key op" type="button" data-operator="+">+</button>

        <button class="key" type="button" data-digit="0">0</button>
        <button class="key" type="button" data-digit=".">.</button>
        <button class="key equals" type="button" data-action="equals">=</button>
      </div>
    </section>
  </main>
  <script src="app.js"></script>
</body>
</html>
"##;

const CALC_CSS: &str = r##":root {
  color-scheme: dark;
  --bg: #131314;
  --card: #1e1f20;
  --key: #282a2c;
  --key-hover: #313437;
  --fn: #3c4043;
  --accent: #6c5ce7;
  --accent-hover: #7d6ff0;
  --text: #e3e3e3;
  --muted: #9aa0a6;
  --dim: #6e7277;
}

* { box-sizing: border-box; }

html, body { height: 100%; }

body {
  margin: 0;
  display: grid;
  place-items: center;
  background:
    radial-gradient(900px 560px at 78% -14%, rgba(108, 92, 231, 0.18) 0%, rgba(19, 19, 20, 0) 62%),
    var(--bg);
  color: var(--text);
  font-family: system-ui, -apple-system, "Segoe UI", Roboto, sans-serif;
}

.stage { width: min(384px, 92vw); }

.card {
  padding: 24px;
  border-radius: 28px;
  background: var(--card);
  box-shadow: 0 28px 72px rgba(0, 0, 0, 0.46);
}

.head { padding: 2px 8px 14px; }

.eyebrow {
  margin: 0 0 6px;
  color: var(--muted);
  font-size: 10.5px;
  letter-spacing: 0.14em;
  text-transform: uppercase;
}

h1 {
  margin: 0;
  font-size: 22px;
  font-weight: 600;
  letter-spacing: -0.01em;
}

.screen {
  padding: 14px 12px 16px;
  border-radius: 20px;
  background: #191a1b;
  text-align: right;
}

.history {
  margin: 0;
  min-height: 16px;
  color: var(--dim);
  font-size: 11.5px;
  line-height: 1.45;
  white-space: pre-line;
  word-break: break-all;
}

.expression {
  margin: 6px 0 2px;
  min-height: 18px;
  color: var(--muted);
  font-size: 13px;
  font-variant-numeric: tabular-nums;
  word-break: break-all;
}

.display {
  display: block;
  font-size: 42px;
  font-weight: 500;
  letter-spacing: -0.02em;
  line-height: 1.1;
  font-variant-numeric: tabular-nums;
  word-break: break-all;
}

.keys {
  display: grid;
  grid-template-columns: repeat(4, 1fr);
  gap: 10px;
  margin-top: 18px;
}

.key {
  height: 54px;
  border: 0;
  border-radius: 999px;
  background: var(--key);
  color: var(--text);
  font: inherit;
  font-size: 18px;
  font-weight: 500;
  cursor: pointer;
  transition: transform 0.12s ease, background 0.15s ease;
}

.key:hover { background: var(--key-hover); }
.key:active { transform: scale(0.95); }

.key.fn {
  background: var(--fn);
  color: #dadce0;
  font-size: 15px;
}

.key.op {
  background: #2f3033;
  color: #a8c7fa;
  font-size: 20px;
}

.key.equals {
  grid-column: span 2;
  background: var(--accent);
  color: #ffffff;
  font-weight: 600;
}

.key.equals:hover { background: var(--accent-hover); }
"##;

const CALC_JS: &str = r##"const display = document.getElementById("display");
const expression = document.getElementById("expression");
const historyElement = document.getElementById("history");

let tokens = [];
let entry = "";
let history = [];
let lastExpression = "";
let justEvaluated = false;

function groupDigits(text) {
  const negative = text.startsWith("-");
  const body = negative ? text.slice(1) : text;
  const parts = body.split(".");
  parts[0] = parts[0].replace(/\B(?=(\d{3})+(?!\d))/g, " ");
  return (negative ? "-" : "") + parts.join(".");
}

function formatValue(value) {
  if (!Number.isFinite(value)) return "Error";
  const rounded = Math.round(value * 1e9) / 1e9;
  return groupDigits(String(rounded));
}

function tokenText(token) {
  return typeof token === "number" ? formatValue(token) : token;
}

function lastNumber() {
  for (let index = tokens.length - 1; index >= 0; index -= 1) {
    if (typeof tokens[index] === "number") return tokens[index];
  }
  return null;
}

function displayValue() {
  if (entry) return groupDigits(entry);
  const value = lastNumber();
  return value === null ? "0" : formatValue(value);
}

function expressionText() {
  if (justEvaluated && !entry) return lastExpression;
  const parts = tokens.map(tokenText);
  if (entry) parts.push(groupDigits(entry));
  return parts.join(" ");
}

function render() {
  display.textContent = displayValue();
  const live = expressionText();
  expression.textContent = live || "\u00A0";
  historyElement.textContent = history.length
    ? history.slice(-3).join("\n")
    : "No history yet";
}

function commitEntry() {
  if (!entry || entry === "-" || entry === ".") return false;
  tokens.push(parseFloat(entry));
  entry = "";
  return true;
}

function pressDigit(digit) {
  if (justEvaluated) {
    tokens = [];
    lastExpression = "";
    justEvaluated = false;
  }
  if (entry.replace(/[-.]/g, "").length >= 15) return;
  if (digit === ".") {
    if (entry.includes(".")) return;
    entry = entry === "" || entry === "-" ? (entry || "0") + "." : entry + ".";
  } else if (entry === "0") {
    entry = digit;
  } else {
    entry += digit;
  }
  render();
}

function pressOperator(operator) {
  justEvaluated = false;
  if (entry) commitEntry();
  const last = tokens[tokens.length - 1];
  if (typeof last === "number") {
    tokens.push(operator);
  } else if (typeof last === "string") {
    tokens[tokens.length - 1] = operator;
  } else if (operator === "-") {
    entry = "-";
  }
  render();
}

function pressPercent() {
  if (entry) {
    const value = parseFloat(entry);
    if (!Number.isFinite(value)) return;
    entry = String(value / 100);
  } else {
    const last = tokens[tokens.length - 1];
    if (typeof last === "number") tokens[tokens.length - 1] = last / 100;
  }
  render();
}

function pressDelete() {
  if (justEvaluated) justEvaluated = false;
  if (entry) {
    entry = entry.slice(0, -1);
    if (entry === "-") entry = "";
    render();
    return;
  }
  const last = tokens.pop();
  if (typeof last === "number") {
    entry = String(last);
  } else if (typeof last === "string" && typeof tokens[tokens.length - 1] === "number") {
    entry = String(tokens.pop());
  }
  render();
}

function clearAll() {
  tokens = [];
  entry = "";
  lastExpression = "";
  justEvaluated = false;
  render();
}

function evaluate(source) {
  let index = 0;

  function peek() {
    return source[index];
  }

  function factor() {
    let sign = 1;
    while (peek() === "+" || peek() === "-") {
      if (peek() === "-") sign = -sign;
      index += 1;
    }
    if (typeof peek() !== "number") throw new Error("Missing operand");
    let value = source[index];
    index += 1;
    while (peek() === "%") {
      value /= 100;
      index += 1;
    }
    return sign * value;
  }

  function term() {
    let value = factor();
    while (peek() === "*" || peek() === "/") {
      const operator = source[index];
      index += 1;
      const right = factor();
      value = operator === "*" ? value * right : value / right;
    }
    return value;
  }

  let value = term();
  while (peek() === "+" || peek() === "-") {
    const operator = source[index];
    index += 1;
    const right = term();
    value = operator === "+" ? value + right : value - right;
  }
  if (index !== source.length) throw new Error("Unexpected token");
  return value;
}

function pressEquals() {
  if (entry) commitEntry();
  while (typeof tokens[tokens.length - 1] === "string") tokens.pop();
  if (!tokens.length) {
    render();
    return;
  }

  const source = tokens.slice();
  const label = source.map(tokenText).join(" ");
  let value;
  try {
    value = evaluate(source);
  } catch (error) {
    display.textContent = "Error";
    expression.textContent = "Invalid expression";
    console.warn("Calculator error:", error.message);
    tokens = [];
    entry = "";
    justEvaluated = true;
    return;
  }

  if (!Number.isFinite(value)) {
    display.textContent = "Error";
    expression.textContent = "Division by zero";
    console.warn("Calculator error: division by zero");
    tokens = [];
    entry = "";
    justEvaluated = true;
    return;
  }

  const formatted = formatValue(value);
  lastExpression = label + " = " + formatted;
  history.push(lastExpression);
  if (history.length > 12) history.shift();
  console.log("Calculator:", label, "=", formatted);

  tokens = [value];
  entry = "";
  justEvaluated = true;
  render();
}

document.querySelectorAll(".key").forEach((button) => {
  button.addEventListener("click", () => {
    if (button.dataset.digit !== undefined) {
      pressDigit(button.dataset.digit);
    } else if (button.dataset.operator !== undefined) {
      pressOperator(button.dataset.operator);
    } else if (button.dataset.action === "clear") {
      clearAll();
    } else if (button.dataset.action === "delete") {
      pressDelete();
    } else if (button.dataset.action === "percent") {
      pressPercent();
    } else if (button.dataset.action === "equals") {
      pressEquals();
    }
  });
});

window.addEventListener("keydown", (event) => {
  if (event.ctrlKey || event.metaKey || event.altKey) return;
  const key = event.key;
  if (/^[0-9]$/.test(key)) {
    pressDigit(key);
    event.preventDefault();
  } else if (key === ".") {
    pressDigit(".");
    event.preventDefault();
  } else if (key === "+" || key === "-" || key === "*" || key === "/") {
    pressOperator(key);
    event.preventDefault();
  } else if (key === "%") {
    pressPercent();
    event.preventDefault();
  } else if (key === "Enter" || key === "=") {
    pressEquals();
    event.preventDefault();
  } else if (key === "Backspace") {
    pressDelete();
    event.preventDefault();
  } else if (key === "Escape" || key === "Delete") {
    clearAll();
    event.preventDefault();
  }
});

render();
"##;

static EXAMPLES: [Example; 4] = [
    Example {
        id: "button-counter",
        title: "Button Alert",
        subtitle: "Alert and counter",
        files: &[
            ("index.html", BUTTON_HTML),
            ("style.css", BUTTON_CSS),
            ("app.js", BUTTON_JS),
        ],
        main: "index.html",
    },
    Example {
        id: "gradient-card",
        title: "CSS Gradient Card",
        subtitle: "CSS gradient",
        files: &[("index.html", GRADIENT_HTML), ("style.css", GRADIENT_CSS)],
        main: "index.html",
    },
    Example {
        id: "multi-file",
        title: "Multi-file App",
        subtitle: "HTML + CSS + JS",
        files: &[
            ("index.html", MULTI_HTML),
            ("style.css", MULTI_CSS),
            ("app.js", MULTI_JS),
        ],
        main: "index.html",
    },
    Example {
        id: "calculator",
        title: "Calculator",
        subtitle: "NodCode keypad",
        files: &[
            ("index.html", CALC_HTML),
            ("style.css", CALC_CSS),
            ("app.js", CALC_JS),
        ],
        main: "index.html",
    },
];

/// All built-in examples.
pub fn all() -> &'static [Example] {
    &EXAMPLES
}

impl Example {
    /// Writes the example files and returns the project folder.
    pub fn materialize(&self, base: &std::path::Path) -> Result<PathBuf, String> {
        let folder = base.join(".nodcode").join("examples").join(self.id);
        if folder.exists() {
            std::fs::remove_dir_all(&folder)
                .map_err(|err| format!("Could not reset example: {err}"))?;
        }
        std::fs::create_dir_all(&folder)
            .map_err(|err| format!("Could not create example folder: {err}"))?;

        for (name, contents) in self.files {
            let path = folder.join(name);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|err| format!("Could not create example folder: {err}"))?;
            }
            std::fs::write(&path, contents)
                .map_err(|err| format!("Could not write {name}: {err}"))?;
        }

        Ok(folder)
    }
}

/// Example card size.
const CARD_SIZE: Vec2 = Vec2::new(250.0, 96.0);
/// Square run button size inside a card.
const RUN_SIZE: f32 = 38.0;
/// Corner radius of the run button.
const RUN_RADIUS: u8 = palette::RADIUS_TILE;
/// Inset of the run button from the card's right edge.
const RUN_INSET: f32 = 16.0;

/// Right-aligned, vertically centred run button inside a card.
fn run_button_rect(card: egui::Rect) -> egui::Rect {
    egui::Rect::from_min_size(
        egui::pos2(
            card.right() - RUN_INSET - RUN_SIZE,
            card.center().y - RUN_SIZE * 0.5,
        ),
        Vec2::splat(RUN_SIZE),
    )
}

#[cfg(test)]
mod tests {
    use super::{run_button_rect, CARD_SIZE, RUN_INSET, RUN_RADIUS, RUN_SIZE};
    use egui::{Pos2, Rect};

    #[test]
    fn run_button_is_38_square_radius_4_right_aligned() {
        assert_eq!(RUN_SIZE, 38.0);
        assert_eq!(RUN_RADIUS, 4);
        let card = Rect::from_min_size(Pos2::ZERO, CARD_SIZE);
        let run = run_button_rect(card);
        assert_eq!(run.size(), egui::vec2(38.0, 38.0));
        assert!((run.right() - (card.right() - RUN_INSET)).abs() < 0.01);
        assert!((run.center().y - card.center().y).abs() < 0.01);
    }

    #[test]
    fn example_card_size_is_stable() {
        assert_eq!(CARD_SIZE, egui::vec2(250.0, 96.0));
    }
}

/// Draws one example card and returns true when the card or its run button is clicked.
pub fn card(ui: &mut egui::Ui, example: &Example) -> bool {
    let (rect, _) = ui.allocate_exact_size(CARD_SIZE, Sense::hover());

    // The run button is registered after the card so it wins hit-testing.
    let card_response = ui.interact(
        rect,
        egui::Id::new(("nodcode_example_card", example.id)),
        Sense::click(),
    );
    let run_rect = run_button_rect(rect);
    let run_response = ui.interact(
        run_rect,
        egui::Id::new(("nodcode_example_run", example.id)),
        Sense::click(),
    );

    let fill = if card_response.hovered() {
        palette::tile_hover()
    } else {
        palette::card()
    };
    let painter = ui.painter().with_clip_rect(rect);
    painter.rect_filled(rect, CornerRadius::same(palette::RADIUS_CARD), fill);
    painter.rect_stroke(
        rect,
        CornerRadius::same(palette::RADIUS_CARD),
        Stroke::new(
            1.0_f32,
            if card_response.hovered() {
                palette::accent_deep()
            } else {
                palette::border()
            },
        ),
        StrokeKind::Inside,
    );

    let inner = rect.shrink2(Vec2::new(16.0, 14.0));
    painter.text(
        inner.left_top(),
        Align2::LEFT_TOP,
        example.title,
        FontId::proportional(15.0),
        palette::text(),
    );
    painter.text(
        egui::pos2(inner.left(), inner.top() + 24.0),
        Align2::LEFT_TOP,
        example.subtitle,
        FontId::proportional(11.5),
        palette::text_muted(),
    );

    let mut x = inner.left() + 3.0;
    for (name, _) in example.files.iter().take(4) {
        let language = Language::from_path(Path::new(*name));
        painter.circle_filled(egui::pos2(x, rect.bottom() - 18.0), 3.0, language.color());
        x += 10.0;
    }

    let run_fill = if run_response.hovered() {
        palette::run_hover()
    } else {
        palette::run()
    };
    painter.rect_filled(run_rect, CornerRadius::same(RUN_RADIUS), run_fill);
    icons::paint(
        &painter,
        run_rect.center(),
        13.0,
        Color32::WHITE,
        Icon::Play,
    );

    let clicked = card_response.clicked() || run_response.clicked();
    if card_response.hovered() || run_response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    clicked
}

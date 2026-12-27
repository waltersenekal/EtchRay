import "./style.css";
import { api, del, patch as patchJson, post, Unauthorized } from "./api";
import type { FarmSnapshot, ImportDevice, JobDetail, JobSummary, MachineConfig, MachineSnapshot, MachineState, Settings } from "./types";

const $ = <T extends Element>(selector: string, root: ParentNode = document): T => {
  const element = root.querySelector<T>(selector);
  if (!element) throw new Error(`Missing element: ${selector}`);
  return element;
};

const viewEl = $<HTMLElement>("#view");
const loginEl = $<HTMLElement>("#login");
const appEl = $<HTMLElement>("#app");
const liveEl = $<HTMLElement>("#live");
const footEl = $<HTMLElement>("#foot");
const modalEl = $<HTMLElement>("#modal");
const toastEl = $<HTMLElement>("#toast");

let snapshot: FarmSnapshot | null = null;
let source: EventSource | null = null;
let signedIn = false;
let structuralKey = "";
let detail: JobDetail | null = null;
let detailFor = "";
let jogStep = 10;
let toastTimer: number | undefined;

type Me = { id: string; username: string; name: string; role: "admin" | "user" };
type TokenRow = { id: string; label: string; created_at: string };
type UserRow = {
  id: string;
  username: string;
  name: string;
  role: "admin" | "user";
  enabled: boolean;
  created_at: string;
  created_by: string | null;
  last_login: string | null;
  tokens: TokenRow[];
};
type AuditRow = {
  at: string;
  actor?: string;
  role?: string;
  ip: string;
  action: string;
  target?: string;
  result: string;
  detail?: string;
};

type Route =
  | { kind: "overview" }
  | { kind: "machine"; id: string }
  | { kind: "machines" }
  | { kind: "users" }
  | { kind: "audit" }
  | { kind: "account" }
  | { kind: "settings" };

let me: Me | null = null;
let usersData: UserRow[] | null = null;
let usersMin = 12;
let auditData: AuditRow[] | null = null;
let myTokens: TokenRow[] | null = null;
let settingsData: Settings | null = null;
let bulkSelected = new Set<string>();
let importQueue: ImportDevice[] = [];
let importCurrent: ImportDevice | null = null;
let importStats = { imported: 0, skipped: 0, failed: 0, unsupported: 0, unsupportedNames: [] as string[], failures: [] as string[] };
let editingMachine: string | null = null;
const auditFilters = { limit: 200, actor: "", result: "", q: "" };

function route(): Route {
  const hash = location.hash.replace(/^#/, "");
  const match = /^\/m\/([^/]+)$/.exec(hash);
  if (match) return { kind: "machine", id: decodeURIComponent(match[1]) };
  if (hash === "/machines") return { kind: "machines" };
  if (hash === "/users") return { kind: "users" };
  if (hash === "/audit") return { kind: "audit" };
  if (hash === "/account") return { kind: "account" };
  if (hash === "/settings") return { kind: "settings" };
  return { kind: "overview" };
}

function machine(id: string): MachineSnapshot | undefined {
  return snapshot?.machines.find((m) => m.id === id);
}

function esc(text: string): string {
  return text.replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[c] ?? c);
}

const LABELS: Record<MachineState, string> = {
  offline: "Offline",
  connecting: "Connecting",
  idle: "Idle",
  occupied: "Controller busy",
  awaiting_load: "Waiting for Start",
  preparing: "Preparing",
  running: "Running",
  paused: "Paused",
  awaiting_unload: "Clear the bed",
  error: "Error"
};

function stateLabel(state: MachineState): string {
  return LABELS[state] ?? state;
}

function stateClass(state: MachineState): string {
  switch (state) {
    case "idle":
      return "ok";
    case "running":
      return "run";
    case "offline":
    case "error":
      return "bad";
    default:
      return "warn";
  }
}

function progress(job: JobSummary | null): number {
  if (!job) return 0;
  return Math.round(Math.min(1, Math.max(0, job.progress)) * 1000) / 10;
}

function fmtDuration(seconds: number): string {
  const total = Math.max(0, Math.round(seconds));
  const h = Math.floor(total / 3600);
  const m = Math.floor((total % 3600) / 60);
  const s = total % 60;
  if (h > 0) return `${h}:${String(m).padStart(2, "0")}:${String(s).padStart(2, "0")}`;
  return `${m}:${String(s).padStart(2, "0")}`;
}

function timeLeft(job: JobSummary): string {
  if (job.state === "done") return "done";
  if (job.state === "cancelled" || job.state === "failed") return job.state;
  return `${fmtDuration(job.remaining_s)} left`;
}

function jobStateLabel(job: JobSummary): string {
  const labels: Record<JobSummary["state"], string> = {
    queued: "Queued",
    awaiting_load: "Waiting for Start",
    preparing: "Preparing",
    running: "Running",
    paused: "Paused",
    done: "Done",
    failed: "Failed",
    cancelled: "Cancelled"
  };
  return labels[job.state] ?? job.state;
}

/** A small picture of the design, when the job came from a plan. */
function jobThumb(job: JobSummary | null, extra = ""): string {
  if (!job?.preview) return `<span class="thumb empty ${extra}"></span>`;
  return `<img class="thumb ${extra}" src="${esc(job.preview)}" alt="" loading="lazy" onerror="this.style.display='none'">`;
}

/** How long a finished job actually ran. Cancelled jobs show the time spent next to the estimate. */
function jobTime(job: JobSummary): string {
  if (job.state === "cancelled" || job.state === "failed") {
    return `${fmtDuration(job.elapsed_s)}/${fmtDuration(job.duration_s)}`;
  }
  return fmtDuration(job.elapsed_s);
}

function toast(message: string, bad = false): void {
  toastEl.textContent = message;
  toastEl.classList.toggle("bad", bad);
  toastEl.classList.remove("hidden");
  window.clearTimeout(toastTimer);
  toastTimer = window.setTimeout(() => toastEl.classList.add("hidden"), 4200);
}

function setLive(ok: boolean): void {
  liveEl.textContent = ok ? "live" : "reconnecting…";
  liveEl.classList.toggle("on", ok);
}

function showLogin(message?: string): void {
  signedIn = false;
  me = null;
  source?.close();
  source = null;
  appEl.classList.add("hidden");
  loginEl.classList.remove("hidden");
  $<HTMLFormElement>("#login-form").classList.remove("hidden");
  $<HTMLFormElement>("#setup-form").classList.add("hidden");
  $<HTMLElement>("#login-error").textContent = message ?? "";
  $<HTMLInputElement>("#username").focus();
}

function showSetup(minPassword: number, token?: string | null): void {
  signedIn = false;
  loginEl.classList.remove("hidden");
  appEl.classList.add("hidden");
  $<HTMLFormElement>("#login-form").classList.add("hidden");
  $<HTMLFormElement>("#setup-form").classList.remove("hidden");
  $<HTMLElement>("#setup-error").textContent = "";
  $<HTMLInputElement>("#setup-password").placeholder = `Password (at least ${minPassword} characters)`;
  if (token) $<HTMLInputElement>("#setup-token").value = token;
  $<HTMLInputElement>("#setup-token").focus();
}

function applyRole(): void {
  const admin = me?.role === "admin";
  document.querySelectorAll<HTMLElement>(".admin-only").forEach((element) => element.classList.toggle("hidden", !admin));
}

function hideLogin(): void {
  loginEl.classList.add("hidden");
  appEl.classList.remove("hidden");
}

function handleError(error: unknown): void {
  if (error instanceof Unauthorized) {
    showLogin("Session expired. Enter the token again.");
    return;
  }
  toast(error instanceof Error ? error.message : String(error), true);
}

async function refresh(): Promise<void> {
  try {
    snapshot = await api<FarmSnapshot>("/api/v1/machines");
    update();
  } catch (error) {
    handleError(error);
  }
}

async function startSession(): Promise<void> {
  try {
    me = await api<Me>("/api/v1/me");
    snapshot = await api<FarmSnapshot>("/api/v1/machines");
  } catch (error) {
    if (error instanceof Unauthorized) showLogin();
    else showLogin("Cannot reach the server.");
    return;
  }
  signedIn = true;
  hideLogin();
  applyRole();
  update(true);
  openStream();
}

function openStream(): void {
  source?.close();
  const events = new EventSource("/api/v1/events");
  source = events;
  events.onopen = () => setLive(true);
  events.onmessage = (event) => {
    try {
      snapshot = JSON.parse(event.data) as FarmSnapshot;
      setLive(true);
      update();
    } catch {
      // Ignore a malformed frame; the next one will arrive shortly.
    }
  };
  events.onerror = () => setLive(false);
}

function structuralKeyFor(current: Route): string {
  if (!snapshot) return "";
  if (current.kind === "users" || current.kind === "audit" || current.kind === "account" || current.kind === "settings") {
    return current.kind;
  }
  if (current.kind === "machines") {
    return `machines:${snapshot.machines.map((m) => m.id).join(",")}`;
  }
  const machines = snapshot.machines
    .map((m) =>
      [
        m.id,
        m.state,
        m.current?.id ?? "",
        m.current?.state ?? "",
        m.queue.map((j) => j.id).join(","),
        m.queue.length,
        m.recent.map((j) => `${j.id}:${j.state}:${Math.round(j.elapsed_s)}`).join(","),
        m.service_lock ?? ""
      ].join("~")
    )
    .join("|");
  return `${current.kind}:${current.kind === "machine" ? current.id : ""}|${machines}`;
}

function update(force = false): void {
  if (!snapshot) return;
  const current = route();
  const key = structuralKeyFor(current);
  if (force || key !== structuralKey) {
    structuralKey = key;
    render(current);
  }
  if (current.kind === "overview" || current.kind === "machine") {
    patch(current);
    ensureDetail(current);
  }
}

function render(current: Route): void {
  if (!snapshot) return;
  switch (current.kind) {
    case "overview":
      document.title = "EtchRay Farm";
      viewEl.innerHTML = overviewHtml();
      break;
    case "machine": {
      const m = machine(current.id);
      if (!m) {
        document.title = "Machine — EtchRay Farm";
        viewEl.innerHTML = `<a class="back" href="#/">← All machines</a><p class="panel">That machine is not in the farm configuration.</p>`;
      } else {
        document.title = `${m.name} · ${stateLabel(m.state)} — EtchRay Farm`;
        viewEl.innerHTML = machineHtml(m);
      }
      break;
    }
    case "machines":
      document.title = "Machines — EtchRay Farm";
      if (me?.role !== "admin") {
        viewEl.innerHTML = `<section class="panel"><p class="muted">Only admins can add or change machines.</p></section>`;
        break;
      }
      viewEl.innerHTML = machinesAdminHtml();
      bindMachineForm();
      break;
    case "users":
      document.title = "Users — EtchRay Farm";
      if (me?.role !== "admin") {
        viewEl.innerHTML = `<section class="panel"><p class="muted">Only admins can manage accounts.</p></section>`;
        break;
      }
      viewEl.innerHTML = usersHtml();
      if (usersData === null) void loadUsers();
      break;
    case "audit":
      document.title = "Audit — EtchRay Farm";
      if (me?.role !== "admin") {
        viewEl.innerHTML = `<section class="panel"><p class="muted">Only admins can read the audit trail.</p></section>`;
        break;
      }
      viewEl.innerHTML = auditHtml();
      if (auditData === null) void loadAudit();
      break;
    case "account":
      document.title = "Account — EtchRay Farm";
      viewEl.innerHTML = accountHtml();
      if (myTokens === null) void loadTokens();
      break;
    case "settings":
      document.title = "Access — EtchRay Farm";
      if (me?.role !== "admin") {
        viewEl.innerHTML = `<section class="panel"><p class="muted">Only admins can change access settings.</p></section>`;
        break;
      }
      viewEl.innerHTML = settingsHtml();
      if (settingsData === null) void loadSettings();
      break;
  }
  footEl.textContent = `EtchRay Farm ${snapshot.server.version} · ${snapshot.machines.length} machine${snapshot.machines.length === 1 ? "" : "s"} · up ${fmtDuration(snapshot.server.uptime_s)} · ${snapshot.server.bind}`;
}

function overviewHtml(): string {
  if (!snapshot) return "";
  const cards = snapshot.machines
    .map(
      (m) => `<a class="card" href="#/m/${encodeURIComponent(m.id)}" data-machine="${esc(m.id)}">
        <input class="pick" type="checkbox" data-action="pick-machine" data-machine="${esc(m.id)}"${bulkSelected.has(m.id) ? " checked" : ""} title="Select for a bulk action">
        <div class="card-top"><h2>${esc(m.name)}</h2><span class="chip ${stateClass(m.state)}" data-role="state">${stateLabel(m.state)}</span></div>
        <div class="card-body">
          <div class="card-copy">
            <p class="sub">${esc(m.driver_label)} · ${esc(m.connection)} · ${m.bed[0]}×${m.bed[1]} mm</p>
            <p class="job" data-role="job">${esc(m.current ? m.current.name : m.message)}</p>
            <div class="bar"><div class="fill" data-role="fill" style="width:${progress(m.current)}%"></div></div>
            <div class="meta"><span data-role="pos">${m.x.toFixed(0)}, ${m.y.toFixed(0)}</span><span data-role="queue">${m.queue.length} queued</span><span data-role="time">${m.current ? timeLeft(m.current) : "—"}</span></div>
          </div>
          ${jobThumb(m.current, "card-thumb")}
        </div>
      </a>`
    )
    .join("");
  const selected = bulkSelected.size;
  const bulk = selected
    ? `<div class="bulkbar">
        <b>${selected} selected</b>
        <button data-action="bulk-unload">Clear beds</button>
        <button class="primary" data-action="bulk-start">Start next</button>
        <button class="danger" data-action="bulk-stop">Stop</button>
        <button class="ghost" data-action="bulk-clear">Clear selection</button>
      </div>`
    : `<div class="bulkbar"><span class="muted">Tick machines to clear beds or start several at once.</span></div>`;
  return `<section class="overview">
    <div class="section-head"><h1>Machines</h1><p class="muted">${snapshot.machines.length} in the farm</p></div>
    ${bulk}
    <div class="cards">${cards || '<p class="empty">No machines configured.</p>'}</div>
  </section>`;
}

function machineHtml(m: MachineSnapshot): string {
  const [w, h] = m.bed;
  // The LaserPecker has no movable head, so Home and Jog would only produce driver errors.
  const movable = m.driver !== "lp2";
  const lock = m.service_lock
    ? `<p class="lock-banner">Locked: ${esc(m.service_lock)} — remote starts are refused.</p>`
    : "";
  const current = m.current;
  const queue = m.queue
    .map(
      (job, index) => `<div class="job-row">
        ${jobThumb(job, "row-thumb")}
        <span class="name">${esc(job.name)}</span>
        <span class="when">${fmtDuration(job.duration_s)}</span>
        <button class="ghost" data-action="queue-up" data-job="${esc(job.id)}"${index === 0 ? " disabled" : ""} title="Move up">↑</button>
        <button class="ghost" data-action="queue-down" data-job="${esc(job.id)}"${index === m.queue.length - 1 ? " disabled" : ""} title="Move down">↓</button>
        <button class="ghost" data-action="cancel" data-job="${esc(job.id)}">Cancel</button>
      </div>`
    )
    .join("");
  const history = m.recent
    .map(
      (job) => `<div class="job-row">
        ${jobThumb(job, "row-thumb")}
        <span class="name">${esc(job.name)}</span>
        <span class="chip ${job.state === "done" ? "ok" : "bad"}">${jobStateLabel(job)}</span>
        <span class="when">${jobTime(job)}</span>
      </div>`
    )
    .join("");
  const historyTotal = m.recent.reduce((sum, job) => sum + job.elapsed_s, 0);
  const steps = [1, 10, 50]
    .map((step) => `<button data-action="step" data-step="${step}" class="${jogStep === step ? "active" : ""}">${step} mm</button>`)
    .join("");
  return `<div data-role="machine" data-id="${esc(m.id)}">
    <a class="back" href="#/">← All machines</a>
    <div class="machine-head">
      <h1>${esc(m.name)}</h1>
      <span class="chip ${stateClass(m.state)}" data-role="state">${stateLabel(m.state)}</span>
      <span class="sub">${esc(m.driver_label)} · ${esc(m.connection)} · ${w}×${h} mm</span>
    </div>
    <div class="cols">
      <div>
        <div class="panel">
          <div class="bed-wrap">
            <svg class="bed" data-role="bed" viewBox="0 0 ${w} ${h}" preserveAspectRatio="xMidYMid meet" aria-label="Machine bed">
              <rect class="bed-rect" x="0.5" y="0.5" width="${Math.max(1, w - 1)}" height="${Math.max(1, h - 1)}" rx="2"></rect>
              <line class="bed-grid" x1="${w / 2}" y1="0" x2="${w / 2}" y2="${h}"></line>
              <line class="bed-grid" x1="0" y1="${h / 2}" x2="${w}" y2="${h / 2}"></line>
              <g data-role="path"></g>
              <circle class="head" data-role="head" r="${Math.max(2, Math.max(w, h) * 0.012)}" cx="${m.x}" cy="${m.y}"></circle>
            </svg>
          </div>
          <div class="bed-meta">
            <span data-role="pos">X ${m.x.toFixed(1)} · Y ${m.y.toFixed(1)} mm</span>
            <span data-role="elapsed">—</span>
            <span data-role="remaining">—</span>
          </div>
        </div>
        <div class="panel">
          <h3>Job on the bed</h3>
          <div class="bed-job">${jobThumb(current, "row-thumb")}<p class="status-line" data-role="job">${current ? `${esc(current.name)} · ${jobStateLabel(current)}` : "Nothing loaded."}</p></div>
          <div class="bar"><div class="fill" data-role="fill" style="width:${progress(current)}%"></div></div>
          <div class="actions" style="margin-top:14px">
            <button class="primary" data-action="start" data-machine="${esc(m.id)}">Start</button>
            <button data-action="pause" data-machine="${esc(m.id)}">Pause</button>
            <button data-action="resume" data-machine="${esc(m.id)}">Resume</button>
            <button data-action="unload" data-machine="${esc(m.id)}">Unload</button>
            <button class="ghost" data-action="skip" data-machine="${esc(m.id)}">Skip</button>
            <button class="danger" data-action="stop" data-machine="${esc(m.id)}">Stop</button>
          </div>
          <p class="empty">A queued job never starts on its own: load the material, then press Start.</p>
        </div>
      </div>
      <div>
        <div class="panel">
          <h3>Machine</h3>
          <p class="status-line" data-role="message">${esc(m.message)}</p>
          ${lock}
          <div class="actions">
            <button data-action="connect" data-machine="${esc(m.id)}">Connect</button>
            <button data-action="disconnect" data-machine="${esc(m.id)}">Disconnect</button>
            ${movable ? `<button data-action="home" data-machine="${esc(m.id)}">Home</button>` : ""}
            <button class="${m.service_lock ? "" : "ghost"}" data-action="${m.service_lock ? "unlock" : "lock"}" data-machine="${esc(m.id)}">${m.service_lock ? "Unlock" : "Lock"}</button>
          </div>
          ${movable ? `<h3>Jog</h3>
          <div class="steps">${steps}</div>
          <div class="jog">
            <span class="spacer-cell"></span><button data-action="jog" data-dx="0" data-dy="-1" data-machine="${esc(m.id)}" aria-label="Jog up">↑</button><span class="spacer-cell"></span>
            <button data-action="jog" data-dx="-1" data-dy="0" data-machine="${esc(m.id)}" aria-label="Jog left">←</button><span class="spacer-cell"></span><button data-action="jog" data-dx="1" data-dy="0" data-machine="${esc(m.id)}" aria-label="Jog right">→</button>
            <span class="spacer-cell"></span><button data-action="jog" data-dx="0" data-dy="1" data-machine="${esc(m.id)}" aria-label="Jog down">↓</button><span class="spacer-cell"></span>
          </div>` : `<p class="empty">The LaserPecker has no movable head, so there is nothing to jog or home.</p>`}
          <div class="kv">
            <span>Driver</span><b>${esc(m.driver_label)}</b>
            <span>Connection</span><b>${esc(m.connection)}</b>
            <span>Controller</span><b data-role="machine-state">${esc(m.machine_state || "—")}</b>
            <span>Start</span><b>${esc(m.start_authority)}</b>
            <span>Queue</span><b>${m.queue.length} / ${m.max_queue}</b>
            <span>Job end</span><b>${m.end_reported ? "reported" : "estimated"}</b>
          </div>
        </div>
      </div>
    </div>
    <div class="panel">
      <h3>Queue (${m.queue.length})</h3>
      ${queue || '<p class="empty">Nothing queued.</p>'}
    </div>
    <div class="panel">
      <h3>History <span class="muted">· total run time ${fmtDuration(historyTotal)}</span></h3>
      ${history || '<p class="empty">No finished jobs yet.</p>'}
    </div>
  </div>`;
}

function patch(current: Route): void {
  if (current.kind === "overview") {
    patchOverview();
    return;
  }
  if (current.kind !== "machine") return;
  const m = machine(current.id);
  if (!m) return;
  patchMachine(m);
}

function patchOverview(): void {
  if (!snapshot) return;
  for (const m of snapshot.machines) {
    const card = viewEl.querySelector<HTMLElement>(`[data-machine="${CSS.escape(m.id)}"]`);
    if (!card) continue;
    const chip = card.querySelector<HTMLElement>('[data-role="state"]');
    if (chip) {
      chip.textContent = stateLabel(m.state);
      chip.className = `chip ${stateClass(m.state)}`;
    }
    const job = card.querySelector<HTMLElement>('[data-role="job"]');
    if (job) job.textContent = m.current ? m.current.name : m.message;
    const fill = card.querySelector<HTMLElement>('[data-role="fill"]');
    if (fill) fill.style.width = `${progress(m.current)}%`;
    const pos = card.querySelector<HTMLElement>('[data-role="pos"]');
    if (pos) pos.textContent = `${m.x.toFixed(0)}, ${m.y.toFixed(0)}`;
    const queue = card.querySelector<HTMLElement>('[data-role="queue"]');
    if (queue) queue.textContent = `${m.queue.length} queued`;
    const time = card.querySelector<HTMLElement>('[data-role="time"]');
    if (time) time.textContent = m.current ? timeLeft(m.current) : "—";
  }
}

function patchMachine(m: MachineSnapshot): void {
  if (!viewEl.querySelector('[data-role="machine"]')) return;
  document.title = `${m.name} · ${stateLabel(m.state)} — EtchRay Farm`;

  const chip = viewEl.querySelector<HTMLElement>('[data-role="state"]');
  if (chip) {
    chip.textContent = stateLabel(m.state);
    chip.className = `chip ${stateClass(m.state)}`;
  }
  const message = viewEl.querySelector<HTMLElement>('[data-role="message"]');
  if (message) message.textContent = m.message;
  const controller = viewEl.querySelector<HTMLElement>('[data-role="machine-state"]');
  if (controller) controller.textContent = m.machine_state || "—";
  const job = viewEl.querySelector<HTMLElement>('[data-role="job"]');
  if (job) job.textContent = m.current ? `${m.current.name} · ${jobStateLabel(m.current)}` : "Nothing loaded.";
  const pos = viewEl.querySelector<HTMLElement>('[data-role="pos"]');
  if (pos) pos.textContent = `X ${m.x.toFixed(1)} · Y ${m.y.toFixed(1)} mm`;
  const fill = viewEl.querySelector<HTMLElement>('[data-role="fill"]');
  if (fill) fill.style.width = `${progress(m.current)}%`;
  const elapsed = viewEl.querySelector<HTMLElement>('[data-role="elapsed"]');
  if (elapsed) elapsed.textContent = m.current ? `${fmtDuration(m.current.elapsed_s)} / ${fmtDuration(m.current.duration_s)}` : "—";
  const remaining = viewEl.querySelector<HTMLElement>('[data-role="remaining"]');
  if (remaining) remaining.textContent = m.current ? timeLeft(m.current) : "—";

  const head = viewEl.querySelector<SVGCircleElement>('[data-role="head"]');
  if (head) {
    head.setAttribute("cx", String(m.x));
    head.setAttribute("cy", String(m.y));
  }
  const path = viewEl.querySelector<SVGGElement>('[data-role="path"]');
  if (path) {
    if (detail && m.current && detail.id === m.current.id && detail.paths.length > 0) {
      path.innerHTML = detail.paths
        .map((points) => `<polyline class="job-path" points="${points.map((p) => `${p[0].toFixed(1)},${p[1].toFixed(1)}`).join(" ")}"></polyline>`)
        .join("");
    } else {
      path.innerHTML = "";
    }
  }

  const disable = (action: string, disabled: boolean): void => {
    viewEl.querySelectorAll<HTMLButtonElement>(`button[data-action="${action}"]`).forEach((button) => {
      button.disabled = disabled;
    });
  };
  const active = m.state === "preparing" || m.state === "running" || m.state === "paused";
  disable("start", m.state !== "awaiting_load" || !!m.service_lock || m.start_authority === "button");
  disable("pause", m.state !== "running");
  disable("resume", m.state !== "paused");
  disable("stop", !active);
  disable("unload", m.state !== "awaiting_unload");
  disable("skip", m.state !== "awaiting_load");
  disable("connect", active || m.state === "connecting");
  disable("disconnect", m.state === "offline");
  disable("home", m.state !== "idle" && m.state !== "awaiting_load" && m.state !== "awaiting_unload");
  disable("jog", m.state !== "idle" && m.state !== "awaiting_load" && m.state !== "awaiting_unload");

  viewEl.querySelectorAll<HTMLElement>(".steps button").forEach((button) => {
    button.classList.toggle("active", Number(button.dataset.step) === jogStep);
  });
}

function ensureDetail(current: Route): void {
  if (current.kind !== "machine") {
    detail = null;
    detailFor = "";
    return;
  }
  const m = machine(current.id);
  const id = m?.current?.id ?? "";
  if (id === detailFor) return;
  detailFor = id;
  detail = null;
  if (!id) return;
  void api<JobDetail>(`/api/v1/jobs/${encodeURIComponent(id)}`)
    .then((job) => {
      if (detailFor !== id) return;
      detail = job;
      const latest = route();
      if (latest.kind === "machine" && machine(latest.id)) patch(latest);
    })
    .catch(() => {
      // The job may have been unloaded between the snapshot and this request.
    });
}

function closeModal(): void {
  modalEl.classList.add("hidden");
  modalEl.innerHTML = "";
}

function machineForAction(element: HTMLElement): MachineSnapshot | undefined {
  const current = route();
  const id = element.dataset.machine ?? (current.kind === "machine" ? current.id : "");
  return machine(id);
}


function usersHtml(): string {
  if (!usersData) return `<section class="panel"><p class="muted">Loading…</p></section>`;
  const rows = usersData
    .map((u) => {
      const tokens = u.tokens.length ? `${u.tokens.length} token${u.tokens.length === 1 ? "" : "s"}` : "—";
      return `<tr>
        <td><b>${esc(u.username)}</b><div class="muted">${esc(u.name)}</div></td>
        <td><span class="badge">${u.role}</span></td>
        <td>${u.enabled ? "enabled" : "disabled"}</td>
        <td class="muted">${esc(u.last_login ?? "never")}</td>
        <td class="muted">${tokens}</td>
        <td class="actions-cell">
          <button class="ghost" data-action="user-role" data-user="${esc(u.id)}" data-role="${u.role === "admin" ? "user" : "admin"}">Make ${u.role === "admin" ? "user" : "admin"}</button>
          <button class="ghost" data-action="user-toggle" data-user="${esc(u.id)}" data-enabled="${u.enabled ? "1" : "0"}">${u.enabled ? "Disable" : "Enable"}</button>
          <button class="ghost" data-action="user-reset" data-user="${esc(u.id)}" data-username="${esc(u.username)}">Reset password</button>
          <button class="danger" data-action="user-delete" data-user="${esc(u.id)}" data-username="${esc(u.username)}">Delete</button>
        </td>
      </tr>`;
    })
    .join("");
  return `<section class="panel">
    <h1>Users</h1>
    <p class="muted">Admins manage accounts and machines; users run the machines.</p>
    <table class="grid">
      <thead><tr><th>User</th><th>Role</th><th>State</th><th>Last sign-in</th><th>API tokens</th><th></th></tr></thead>
      <tbody>${rows || `<tr><td colspan="6" class="muted">No accounts.</td></tr>`}</tbody>
    </table>
    <h3 style="margin-top:18px">Add a user</h3>
    <div class="row">
      <input id="new-username" placeholder="Username" autocomplete="off" />
      <input id="new-name" placeholder="Full name (optional)" autocomplete="off" />
      <select id="new-role"><option value="user">user</option><option value="admin">admin</option></select>
      <input id="new-password" type="password" placeholder="Password (min ${usersMin})" autocomplete="new-password" />
      <button class="primary" data-action="user-add">Add user</button>
    </div>
  </section>`;
}

function accountHtml(): string {
  const tokens = (myTokens ?? [])
    .map(
      (t) =>
        `<div class="job-row"><span class="name">${esc(t.label)}</span><span class="when">${esc(t.created_at)}</span><button class="ghost" data-action="token-revoke" data-token="${esc(t.id)}">Revoke</button></div>`
    )
    .join("");
  return `<section class="panel">
    <h1>Account</h1>
    <p class="muted">Signed in as <b>${esc(me?.username ?? "")}</b>${me ? ` (${me.role})` : ""}.</p>
    <h3>Change password</h3>
    <div class="row">
      <input id="pw-current" type="password" placeholder="Current password" autocomplete="current-password" />
      <input id="pw-new" type="password" placeholder="New password (min ${usersMin})" autocomplete="new-password" />
      <button class="primary" data-action="password-change">Change password</button>
    </div>
    <h3 style="margin-top:18px">API tokens</h3>
    <p class="muted">For scripts and the desktop app. A token is shown once, when it is created.</p>
    ${tokens || `<p class="muted">No tokens.</p>`}
    <div class="row">
      <input id="token-label" placeholder="Label (e.g. laptop)" />
      <button data-action="token-add">Create token</button>
    </div>
    <pre id="token-shown" class="hidden" style="white-space:pre-wrap;word-break:break-all"></pre>
  </section>`;
}

function auditHtml(): string {
  const rows = (auditData ?? [])
    .map(
      (e) => `<tr>
        <td class="muted">${esc(e.at)}</td>
        <td>${esc(e.actor ?? "—")}${e.role ? `<div class="muted">${esc(e.role)}</div>` : ""}</td>
        <td>${esc(e.action)}${e.target ? `<div class="muted">${esc(e.target)}</div>` : ""}</td>
        <td class="${e.result === "ok" ? "result-ok" : `result-${e.result}`}">${esc(e.result)}</td>
        <td class="muted">${esc(e.ip)}</td>
        <td class="muted">${esc(e.detail ?? "")}</td>
      </tr>`
    )
    .join("");
  return `<section class="panel">
    <h1>Audit trail</h1>
    <div class="row">
      <input id="audit-actor" placeholder="Actor (username)" value="${esc(auditFilters.actor)}" />
      <select id="audit-result">
        <option value="">any result</option>
        ${["ok", "denied", "failed"].map((r) => `<option value="${r}"${auditFilters.result === r ? " selected" : ""}>${r}</option>`).join("")}
      </select>
      <input id="audit-q" placeholder="Search action, target or detail" value="${esc(auditFilters.q)}" />
      <button class="primary" data-action="audit-refresh">Refresh</button>
    </div>
    <table class="grid">
      <thead><tr><th>Time</th><th>Actor</th><th>Action</th><th>Result</th><th>From</th><th>Detail</th></tr></thead>
      <tbody>${rows || `<tr><td colspan="6" class="muted">No entries.</td></tr>`}</tbody>
    </table>
  </section>`;
}

async function loadUsers(): Promise<void> {
  try {
    const data = await api<{ users: UserRow[]; min_password: number }>("/api/v1/users");
    usersData = data.users;
    usersMin = data.min_password;
    if (route().kind === "users") render(route());
  } catch (error) {
    handleError(error);
  }
}

async function loadAudit(): Promise<void> {
  const params = new URLSearchParams({ limit: String(auditFilters.limit) });
  if (auditFilters.actor) params.set("actor", auditFilters.actor);
  if (auditFilters.result) params.set("result", auditFilters.result);
  if (auditFilters.q) params.set("q", auditFilters.q);
  try {
    auditData = (await api<{ entries: AuditRow[] }>(`/api/v1/audit?${params.toString()}`)).entries;
    if (route().kind === "audit") render(route());
  } catch (error) {
    handleError(error);
  }
}

async function loadTokens(): Promise<void> {
  try {
    myTokens = (await api<{ tokens: TokenRow[] }>("/api/v1/me/tokens")).tokens;
    if (route().kind === "account") render(route());
  } catch (error) {
    handleError(error);
  }
}

async function addUser(): Promise<void> {
  const username = $<HTMLInputElement>("#new-username").value.trim();
  const name = $<HTMLInputElement>("#new-name").value.trim();
  const role = $<HTMLSelectElement>("#new-role").value;
  const password = $<HTMLInputElement>("#new-password").value;
  if (!username || !password) {
    toast("Username and password are required.", true);
    return;
  }
  await post("/api/v1/users", { username, name, role, password });
  toast(`${username} added.`);
  await loadUsers();
}



function settingsHtml(): string {
  if (!settingsData) return `<section class="panel"><p class="muted">Loading…</p></section>`;
  const s = settingsData;
  const cert = s.certificate
    ? `<p class="muted">Certificate: ${esc(s.certificate.subject)} · names: ${s.certificate.sans.map((n) => esc(n)).join(", ")} · valid ${esc(s.certificate.not_after)}</p>`
    : `<p class="muted">No certificate yet. Turning HTTPS on creates a self-signed one.</p>`;
  const links = s.urls.length ? `<p class="muted">Open: ${s.urls.map((u) => `<a href="${esc(u)}">${esc(u)}</a>`).join(" · ")}</p>` : "";
  return `<section class="panel">
    <h1>Access</h1>
    <p class="muted">
      Caddy sits in front of the farm. The certificate is self-signed, so browsers warn until you
      accept it once. Keep at least one of HTTP and HTTPS on.
    </p>
    <div class="row">
      <label class="muted"><input id="s-http" type="checkbox"${s.http ? " checked" : ""} /> HTTP on port</label>
      <input id="s-http-port" type="number" min="1" max="65535" value="${s.http_port}" />
      <label class="muted"><input id="s-https" type="checkbox"${s.https ? " checked" : ""} /> HTTPS on port</label>
      <input id="s-https-port" type="number" min="1" max="65535" value="${s.https_port}" />
    </div>
    <div class="row">
      <input id="s-hostname" placeholder="Hostname (optional)" value="${esc(s.hostname)}" />
      <button class="primary" data-action="settings-save">Save</button>
    </div>
    ${links}
    ${cert}
    <p class="muted">
      Caddy forwards to ${esc(s.upstream)}. Any free ports work; changing one moves the site, and the
      daemon's own port stays reachable directly as the recovery path.
    </p>
  </section>
  <section class="panel">
    <h1>MCP server</h1>
    <p class="muted">
      Let an AI client manage the farm through the Model Context Protocol at
      <code>${esc(s.mcp.path)}</code>, authenticated with a user API token as
      <code>Authorization: Bearer &lt;token&gt;</code>.
    </p>
    <label><input id="mcp-enabled" type="checkbox"${s.mcp.enabled ? " checked" : ""} /> Run the farm MCP endpoint</label>
    <label style="display:block;margin-top:.6rem">
      <input id="mcp-allow-machine" type="checkbox"${s.mcp.allow_machine ? " checked" : ""} />
      I understand the risk and allow AI tools to move or fire my laser
    </label>
    <p class="muted">
      Machine-control tools stay hidden from discovery and are refused until this is ticked. Starting
      or resuming a job still obeys each machine's start authority and service lock, and every call
      is recorded in the audit trail.
    </p>
    <details>
      <summary>Tools (${s.mcp.tools.filter((t) => t.enabled && t.available).length}/${s.mcp.tools.length} available)</summary>
      <div style="margin-top:.6rem">
        ${s.mcp.tools
          .map(
            (t) => `<label style="display:block;margin:.25rem 0${t.available ? "" : ";opacity:.55"}">
              <input class="mcp-tool" data-name="${esc(t.name)}" type="checkbox"${
                t.enabled ? " checked" : ""
              }${t.available ? "" : " disabled"} />
              <code>${esc(t.name)}</code> <span class="muted">${esc(t.description)}</span>
            </label>`
          )
          .join("")}
      </div>
    </details>
    <div class="row">
      <button class="primary" data-action="settings-save">Save</button>
    </div>
  </section>`;
}

async function loadSettings(): Promise<void> {
  try {
    settingsData = await api<Settings>("/api/v1/settings");
    if (route().kind === "settings") render(route());
  } catch (error) {
    handleError(error);
  }
}

/** Usual home corner for each controller, matching the desktop's device defaults. */
function defaultOrigin(driver: MachineConfig["driver"]): MachineConfig["origin"] {
  switch (driver) {
    case "ruida":
      return "TopRight";
    case "grbl":
      return "BottomLeft";
    case "galvo":
    case "k40":
    case "moshi":
    case "newly":
    case "lp2":
      return "TopLeft";
  }
}

function bindMachineForm(): void {
  const driver = viewEl.querySelector<HTMLSelectElement>("#m-driver");
  const origin = viewEl.querySelector<HTMLSelectElement>("#m-origin");
  if (!driver || !origin || editingMachine) return;
  driver.onchange = () => {
    origin.value = defaultOrigin(driver.value as MachineConfig["driver"]);
  };
}

function machinesAdminHtml(): string {
  if (!snapshot) return "";
  const editing: MachineConfig | undefined = editingMachine
    ? snapshot.machines.find((m) => m.id === editingMachine)?.config
    : undefined;
  const rows = snapshot.machines
    .map(
      (m) => `<tr>
        <td><b>${esc(m.name)}</b><div class="muted">${esc(m.id)}</div></td>
        <td>${esc(m.driver_label)}</td>
        <td>${esc(m.connection)}</td>
        <td>${m.bed[0]}×${m.bed[1]} mm</td>
        <td>${esc(m.start_authority)}</td>
        <td><span class="chip ${stateClass(m.state)}">${stateLabel(m.state)}</span></td>
        <td>${m.current ? `<div class="now-job">${jobThumb(m.current, "row-thumb")}<span>${esc(m.current.name)}</span></div>` : `<span class="muted">—</span>`}</td>
        <td class="actions-cell">
          <button class="ghost" data-action="machine-edit" data-id="${esc(m.id)}">Edit</button>
          <button class="danger" data-action="machine-delete" data-id="${esc(m.id)}">Delete</button>
        </td>
      </tr>`
    )
    .join("");
  const driver = editing?.driver ?? "grbl";
  const origin = editing?.origin ?? defaultOrigin(driver);
  return `<section class="panel">
    <h1>Machines</h1>
    <p class="muted">Changing a machine restarts its connection. Stop it and clear its queue first.</p>
    <div class="row"><button class="ghost" data-action="machines-import">Import machines from a file…</button></div>
    <table class="grid">
      <thead><tr><th>Machine</th><th>Driver</th><th>Connection</th><th>Bed</th><th>Start</th><th>State</th><th>Now</th><th></th></tr></thead>
      <tbody>${rows}</tbody>
    </table>
    <h3 style="margin-top:18px">${editing ? `Edit ${esc(editing.name)}` : "Add a machine"}</h3>
    <div class="row">
      <input id="m-name" placeholder="Name" value="${esc(editing?.name ?? "")}" />
      <select id="m-driver">
        <option value="grbl"${driver === "grbl" ? " selected" : ""}>GRBL (serial)</option>
        <option value="ruida"${driver === "ruida" ? " selected" : ""}>Ruida (Ethernet)</option>
        <option value="galvo"${driver === "galvo" ? " selected" : ""}>Galvo (BJJCZ, USB)</option>
        <option value="k40"${driver === "k40" ? " selected" : ""}>K40 / Lihuiyu M2/M3 Nano (USB)</option>
        <option value="moshi"${driver === "moshi" ? " selected" : ""}>Moshiboard MS10105 (USB)</option>
        <option value="newly"${driver === "newly" ? " selected" : ""}>NewlyDraw / Newly (USB)</option>
        <option value="lp2"${driver === "lp2" ? " selected" : ""}>LaserPecker 2 (USB)</option>
      </select>
      <input id="m-bedw" type="number" min="1" step="1" placeholder="Bed W" value="${editing?.bed[0] ?? 600}" />
      <input id="m-bedh" type="number" min="1" step="1" placeholder="Bed H" value="${editing?.bed[1] ?? 400}" />
      <input id="m-queue" type="number" min="1" placeholder="Queue" value="${editing?.max_queue ?? 50}" />
    </div>
    <div class="row">
      <input id="m-serial" placeholder="Serial port (GRBL / LP2 / USB Ruida)" value="${esc(editing?.serial_port ?? "")}" />
      <input id="m-baud" type="number" placeholder="Baud" value="${editing?.baud ?? 115200}" />
      <select id="m-dialect">
        ${["Grbl", "GrblM3", "Smoothieware", "Marlin", "Custom"]
          .map((d) => `<option value="${d}"${(editing?.grbl_dialect ?? "Grbl") === d ? " selected" : ""}>G-code: ${d}</option>`)
          .join("")}
      </select>
      <input id="m-smax" type="number" min="0" placeholder="S max (0 = default)" value="${editing?.grbl_s_max ?? 0}" />
      <label class="muted"><input id="m-dtr" type="checkbox"${editing?.dtr ? " checked" : ""} /> DTR reset</label>
      <input id="m-ip" placeholder="IP address (Ruida)" value="${esc(editing?.ip ?? "")}" />
      <label class="muted"><input id="m-ruida-usb" type="checkbox"${editing?.ruida_usb ? " checked" : ""} /> Ruida over USB</label>
      <select id="m-model">
        ${["rdc644x", "rdc634xg", "rdl9635"]
          .map((model) => `<option value="${model}"${(editing?.ruida_model ?? "rdc644x") === model ? " selected" : ""}>${model}</option>`)
          .join("")}
      </select>
    </div>
    <div class="row">
      <input id="m-galvo-lens" type="number" min="1" step="1" placeholder="Galvo lens mm" value="${editing?.galvo_lens ?? 110}" />
      <select id="m-galvo-source">
        ${["fiber", "co2", "uv"].map((s) => `<option value="${s}"${(editing?.galvo_source ?? "fiber") === s ? " selected" : ""}>source: ${s}</option>`).join("")}
      </select>
      <label class="muted"><input id="m-galvo-flip-x" type="checkbox"${editing?.galvo_flip_x ? " checked" : ""} /> flip X</label>
      <label class="muted"><input id="m-galvo-flip-y" type="checkbox"${editing?.galvo_flip_y ?? true ? " checked" : ""} /> flip Y</label>
      <label class="muted"><input id="m-galvo-swap" type="checkbox"${editing?.galvo_swap_xy ?? true ? " checked" : ""} /> swap XY</label>
      <label class="muted"><input id="m-moshi-flip-x" type="checkbox"${editing?.moshi_flip_x ? " checked" : ""} /> Moshi flip X</label>
      <label class="muted"><input id="m-moshi-flip-y" type="checkbox"${editing?.moshi_flip_y ? " checked" : ""} /> Moshi flip Y</label>
      <label class="muted"><input id="m-moshi-swap" type="checkbox"${editing?.moshi_swap_xy ? " checked" : ""} /> Moshi swap XY</label>
      <label class="muted"><input id="m-lp2-roller" type="checkbox"${editing?.lp2_roller ? " checked" : ""} /> LP2 roller</label>
    </div>
    <div class="row">
      <label class="muted"><input id="m-k40-m3" type="checkbox"${editing?.k40_m3 ? " checked" : ""} /> K40 M3 Nano</label>
      <label class="muted"><input id="m-k40-pwm" type="checkbox"${editing?.k40_pwm ? " checked" : ""} /> Hardware PWM</label>
      <input id="m-k40-scale" type="number" min="1" max="50" placeholder="K40 PWM max power %" value="${editing?.k40_power_scale ?? 30}" />
      <input id="m-newly-power" type="number" min="1" max="100" placeholder="Newly max power %" value="${editing?.newly?.max_power ?? 20}" />
      <label class="muted"><input id="m-newly-pwm" type="checkbox"${editing?.newly?.pwm_enabled ? " checked" : ""} /> Newly PWM</label>
      <input id="m-newly-freq" type="number" min="1" max="255" placeholder="PWM kHz" value="${editing?.newly?.pwm_frequency ?? 2}" />
      <input id="m-newly-cut" type="number" min="0" max="255" placeholder="Cut current" value="${editing?.newly?.cut_dc ?? 100}" />
      <input id="m-newly-move" type="number" min="0" max="255" placeholder="Move current" value="${editing?.newly?.move_dc ?? 100}" />
      <label class="muted"><input id="m-newly-flip-x" type="checkbox"${editing?.newly?.flip_x ? " checked" : ""} /> Newly flip X</label>
      <label class="muted"><input id="m-newly-flip-y" type="checkbox"${editing?.newly?.flip_y ? " checked" : ""} /> Newly flip Y</label>
      <label class="muted"><input id="m-newly-swap" type="checkbox"${editing?.newly?.swap_xy ? " checked" : ""} /> Newly swap XY</label>
    </div>
    <div class="row">
      <select id="m-origin">
        ${["TopRight", "BottomLeft", "TopLeft", "BottomRight"]
          .map((o) => `<option value="${o}"${origin === o ? " selected" : ""}>origin: ${o}</option>`)
          .join("")}
      </select>
      <input id="m-rapid" type="number" min="1" placeholder="Travel mm/s" value="${editing?.rapid_speed ?? 100}" />
      <select id="m-authority">
        ${["any", "local", "button"]
          .map((a) => `<option value="${a}"${(editing?.start_authority ?? "any") === a ? " selected" : ""}>start: ${a}</option>`)
          .join("")}
      </select>
      <label class="muted"><input id="m-auto" type="checkbox"${(editing?.auto_connect ?? true) ? " checked" : ""} /> connect at start</label>
      <button class="primary" data-action="machine-save">${editing ? "Save changes" : "Add machine"}</button>
      ${editing ? `<button class="ghost" data-action="machine-cancel">Cancel</button>` : ""}
    </div>
  </section>`;
}


function pickImportFile(): void {
  const input = document.createElement("input");
  input.type = "file";
  input.accept = ".erdev,.bcdev,application/json";
  input.onchange = () => {
    const file = input.files?.[0];
    if (file) void importDeviceFile(file);
  };
  input.click();
}

async function importDeviceFile(file: File): Promise<void> {
  try {
    const text = await file.text();
    const result = await api<{ devices: ImportDevice[] }>("/api/v1/machines/import", {
      method: "POST",
      body: JSON.stringify({ file: text })
    });
    importQueue = result.devices;
    importStats = { imported: 0, skipped: 0, failed: 0, unsupported: 0, unsupportedNames: [], failures: [] };
    await runImportQueue();
  } catch (error) {
    handleError(error);
  }
}

/** Walks the imported machines: silent when the file has everything, a dialog when it does not. */
async function runImportQueue(): Promise<void> {
  while (importQueue.length > 0) {
    const device = importQueue.shift();
    if (!device) break;
    if (!device.supported) {
      importStats.unsupported += 1;
      importStats.unsupportedNames.push(`${device.name} (${device.reason ?? "not supported"})`);
      continue;
    }
    if (device.needs.length > 0) {
      showImportDialog(device);
      return;
    }
    await importOne(device, {});
  }
  showImportSummary();
}

async function importOne(device: ImportDevice, overrides: Partial<MachineConfig>): Promise<void> {
  try {
    await post("/api/v1/machines", { ...device.draft, ...overrides });
    importStats.imported += 1;
  } catch (error) {
    importStats.failed += 1;
    importStats.failures.push(`${device.name}: ${error instanceof Error ? error.message : String(error)}`);
  }
  await refresh();
}

function showImportDialog(device: ImportDevice): void {
  importCurrent = device;
  const fields = device.needs
    .map((need) => {
      if (need === "ip") {
        return `<label class="field">Ethernet address (IP)<input id="imp-ip" value="${esc(device.draft.ip)}" placeholder="192.168.1.51"></label>`;
      }
      if (need === "serial_port") {
        return `<label class="field">Serial port on the farm server<input id="imp-serial_port" value="${esc(device.draft.serial_port)}" placeholder="/dev/serial/by-id/usb-…"></label>`;
      }
      return "";
    })
    .join("");
  modalEl.innerHTML = `<div class="modal-card">
    <div class="modal-head"><h2>${esc(device.name)} needs a little more</h2></div>
    <p class="muted">These settings only make sense on the server, so the file cannot supply them.</p>
    ${device.notes.map((n) => `<p class="muted">${esc(n)}</p>`).join("")}
    ${fields}
    <div class="modal-actions">
      <button class="ghost" data-action="import-skip">Skip this machine</button>
      <button class="primary" data-action="import-submit">Import</button>
    </div>
  </div>`;
  modalEl.classList.remove("hidden");
}

async function submitImport(): Promise<void> {
  const device = importCurrent;
  if (!device) return;
  const overrides: Partial<MachineConfig> = {};
  if (device.needs.includes("ip")) overrides.ip = $<HTMLInputElement>("#imp-ip").value.trim();
  if (device.needs.includes("serial_port")) overrides.serial_port = $<HTMLInputElement>("#imp-serial_port").value.trim();
  importCurrent = null;
  closeModal();
  await importOne(device, overrides);
  await runImportQueue();
}

async function skipImport(): Promise<void> {
  if (importCurrent) {
    importStats.skipped += 1;
    importCurrent = null;
  }
  closeModal();
  await runImportQueue();
}

function showImportSummary(): void {
  const lines = [`Imported ${importStats.imported} machine${importStats.imported === 1 ? "" : "s"}.`];
  if (importStats.skipped) lines.push(`Skipped ${importStats.skipped}.`);
  if (importStats.failed) lines.push(`Failed ${importStats.failed}.`);
  if (importStats.unsupported) lines.push(`Not supported: ${importStats.unsupportedNames.join("; ")}.`);
  if (importStats.failures.length) lines.push(importStats.failures.join("; "));
  modalEl.innerHTML = `<div class="modal-card">
    <div class="modal-head"><h2>Import finished</h2></div>
    ${lines.map((line) => `<p>${esc(line)}</p>`).join("")}
    <div class="modal-actions"><button class="primary" data-action="close-modal">Done</button></div>
  </div>`;
  modalEl.classList.remove("hidden");
}

async function saveMachine(): Promise<void> {
  const existing = editingMachine ? machine(editingMachine)?.config : undefined;
  const body = {
    name: $<HTMLInputElement>("#m-name").value.trim(),
    driver: $<HTMLSelectElement>("#m-driver").value,
    bed: [Number($<HTMLInputElement>("#m-bedw").value), Number($<HTMLInputElement>("#m-bedh").value)],
    max_queue: Number($<HTMLInputElement>("#m-queue").value) || 50,
    start_authority: $<HTMLSelectElement>("#m-authority").value,
    auto_connect: $<HTMLInputElement>("#m-auto").checked,
    serial_port: $<HTMLInputElement>("#m-serial").value.trim(),
    baud: Number($<HTMLInputElement>("#m-baud").value) || 115200,
    dtr: $<HTMLInputElement>("#m-dtr").checked,
    grbl_dialect: $<HTMLSelectElement>("#m-dialect").value,
    grbl_s_max: Number($<HTMLInputElement>("#m-smax").value) || 0,
    grbl_custom: existing?.grbl_custom ?? {},
    start_gcode: existing?.start_gcode ?? "",
    end_gcode: existing?.end_gcode ?? "",
    air_m7: existing?.air_m7 ?? false,
    ip: $<HTMLInputElement>("#m-ip").value.trim(),
    ruida_model: $<HTMLSelectElement>("#m-model").value,
    ruida_usb: $<HTMLInputElement>("#m-ruida-usb").checked,
    galvo_lens: Number($<HTMLInputElement>("#m-galvo-lens").value) || 110,
    galvo_source: $<HTMLSelectElement>("#m-galvo-source").value,
    galvo_flip_x: $<HTMLInputElement>("#m-galvo-flip-x").checked,
    galvo_flip_y: $<HTMLInputElement>("#m-galvo-flip-y").checked,
    galvo_swap_xy: $<HTMLInputElement>("#m-galvo-swap").checked,
    moshi_flip_x: $<HTMLInputElement>("#m-moshi-flip-x").checked,
    moshi_flip_y: $<HTMLInputElement>("#m-moshi-flip-y").checked,
    moshi_swap_xy: $<HTMLInputElement>("#m-moshi-swap").checked,
    k40_m3: $<HTMLInputElement>("#m-k40-m3").checked,
    k40_pwm: $<HTMLInputElement>("#m-k40-pwm").checked,
    k40_power_scale: Number($<HTMLInputElement>("#m-k40-scale").value) || 30,
    newly: {
      max_power: Number($<HTMLInputElement>("#m-newly-power").value) || 20,
      max_pulse_power: existing?.newly?.max_pulse_power ?? 65,
      pwm_enabled: $<HTMLInputElement>("#m-newly-pwm").checked,
      pwm_frequency: Number($<HTMLInputElement>("#m-newly-freq").value) || 2,
      cut_dc: Number($<HTMLInputElement>("#m-newly-cut").value) || 0,
      move_dc: Number($<HTMLInputElement>("#m-newly-move").value) || 0,
      moving_speed: existing?.newly?.moving_speed ?? 100,
      flip_x: $<HTMLInputElement>("#m-newly-flip-x").checked,
      flip_y: $<HTMLInputElement>("#m-newly-flip-y").checked,
      swap_xy: $<HTMLInputElement>("#m-newly-swap").checked
    },
    lp2_roller: $<HTMLInputElement>("#m-lp2-roller").checked,
    origin: $<HTMLSelectElement>("#m-origin").value,
    rapid_speed: Number($<HTMLInputElement>("#m-rapid").value) || 100
  };
  if (!body.name) {
    toast("Give the machine a name.", true);
    return;
  }
  if (editingMachine) {
    await patchJson(`/api/v1/machines/${encodeURIComponent(editingMachine)}`, body);
    toast("Machine updated.");
    editingMachine = null;
  } else {
    const result = await post<{ id: string }>("/api/v1/machines", body);
    toast(`Machine ${result.id} added.`);
  }
  await refresh();
  render(route());
}


async function bulkAction(kind: "unload" | "start" | "stop"): Promise<void> {
  const ids = [...bulkSelected];
  let done = 0;
  const skipped: string[] = [];
  for (const id of ids) {
    const m = machine(id);
    if (!m) {
      skipped.push(id);
      continue;
    }
    try {
      if (kind === "unload") {
        if (m.current) await post(`/api/v1/jobs/${encodeURIComponent(m.current.id)}/unload`);
        else await post(`/api/v1/machines/${encodeURIComponent(id)}/unload`);
      } else {
        if (!m.current) {
          skipped.push(m.name);
          continue;
        }
        await post(`/api/v1/jobs/${encodeURIComponent(m.current.id)}/${kind}`);
      }
      done += 1;
    } catch {
      skipped.push(m.name);
    }
  }
  const verb = kind === "unload" ? "Cleared" : kind === "start" ? "Started" : "Stopped";
  toast(`${verb} ${done} machine(s)${skipped.length ? ` · ${skipped.length} skipped (${skipped.join(", ")})` : ""}`, done === 0);
  await refresh();
}

async function moveJob(id: string, delta: number): Promise<void> {
  if (!id) return;
  await post(`/api/v1/jobs/${encodeURIComponent(id)}/move`, { delta });
  await refresh();
}

async function act(action: string, element: HTMLElement): Promise<void> {
  try {
    switch (action) {
      case "settings-save": {
        const body = {
          http: $<HTMLInputElement>("#s-http").checked,
          https: $<HTMLInputElement>("#s-https").checked,
          http_port: Number($<HTMLInputElement>("#s-http-port").value),
          https_port: Number($<HTMLInputElement>("#s-https-port").value),
          hostname: $<HTMLInputElement>("#s-hostname").value.trim(),
          mcp_enabled: $<HTMLInputElement>("#mcp-enabled").checked,
          mcp_allow_machine: $<HTMLInputElement>("#mcp-allow-machine").checked,
          mcp_disabled_tools: Array.from(document.querySelectorAll<HTMLInputElement>("input.mcp-tool"))
            .filter((el) => !el.checked)
            .map((el) => el.dataset.name ?? "")
            .filter((name) => name !== "")
        };
        settingsData = await api<Settings>("/api/v1/settings", { method: "PUT", body: JSON.stringify(body) });
        render(route());
        toast("Settings saved. Caddy reloads within a second.");
        return;
      }
      case "machines-import":
        pickImportFile();
        return;
      case "import-submit":
        await submitImport();
        return;
      case "import-skip":
        await skipImport();
        return;
      case "close-modal":
        closeModal();
        return;
      case "pick-machine": {
        const id = element.dataset.machine ?? "";
        if (id) {
          if ((element as HTMLInputElement).checked) bulkSelected.add(id);
          else bulkSelected.delete(id);
        }
        render(route());
        return;
      }
      case "bulk-clear":
        bulkSelected.clear();
        render(route());
        return;
      case "bulk-unload":
        await bulkAction("unload");
        return;
      case "bulk-start":
        await bulkAction("start");
        return;
      case "bulk-stop":
        if (!window.confirm("Stop the job on every selected machine?")) return;
        await bulkAction("stop");
        return;
      case "queue-up":
        await moveJob(element.dataset.job ?? "", -1);
        return;
      case "queue-down":
        await moveJob(element.dataset.job ?? "", 1);
        return;
      case "machine-edit":
        editingMachine = element.dataset.id ?? null;
        render(route());
        return;
      case "machine-cancel":
        editingMachine = null;
        render(route());
        return;
      case "machine-save":
        await saveMachine();
        return;
      case "machine-delete": {
        const id = element.dataset.id ?? "";
        if (!window.confirm(`Delete ${id}? It is removed from the farm configuration.`)) return;
        await del(`/api/v1/machines/${encodeURIComponent(id)}`);
        toast("Machine deleted.");
        editingMachine = null;
        await refresh();
        render(route());
        return;
      }
      case "user-add":
        await addUser();
        return;
      case "user-toggle": {
        const enabled = element.dataset.enabled === "1";
        await patchJson(`/api/v1/users/${encodeURIComponent(element.dataset.user ?? "")}`, { enabled: !enabled });
        await loadUsers();
        return;
      }
      case "user-role":
        await patchJson(`/api/v1/users/${encodeURIComponent(element.dataset.user ?? "")}`, { role: element.dataset.role });
        await loadUsers();
        return;
      case "user-reset": {
        const username = element.dataset.username ?? "the user";
        const password = window.prompt(`New password for ${username} (at least ${usersMin} characters):`);
        if (!password) return;
        await patchJson(`/api/v1/users/${encodeURIComponent(element.dataset.user ?? "")}`, { password });
        toast(`Password for ${username} changed.`);
        await loadUsers();
        return;
      }
      case "user-delete": {
        const username = element.dataset.username ?? "this user";
        if (!window.confirm(`Delete ${username}? Their sessions and tokens stop working immediately.`)) return;
        await del(`/api/v1/users/${encodeURIComponent(element.dataset.user ?? "")}`);
        toast(`${username} deleted.`);
        await loadUsers();
        return;
      }
      case "audit-refresh":
        auditFilters.actor = $<HTMLInputElement>("#audit-actor").value.trim();
        auditFilters.result = $<HTMLSelectElement>("#audit-result").value;
        auditFilters.q = $<HTMLInputElement>("#audit-q").value.trim();
        auditData = null;
        await loadAudit();
        return;
      case "password-change": {
        const current = $<HTMLInputElement>("#pw-current").value;
        const next = $<HTMLInputElement>("#pw-new").value;
        if (!next) {
          toast("Enter the new password.", true);
          return;
        }
        await post("/api/v1/me/password", { current, new: next });
        toast("Password changed.");
        render(route());
        return;
      }
      case "token-add": {
        const label = $<HTMLInputElement>("#token-label").value.trim();
        const result = await post<{ token: string; token_info: TokenRow }>("/api/v1/me/tokens", { label });
        myTokens = null;
        await loadTokens();
        const box = $<HTMLElement>("#token-shown");
        box.textContent = result.token;
        box.classList.remove("hidden");
        toast("Token created — copy it now, it is not shown again.");
        return;
      }
      case "token-revoke":
        await del(`/api/v1/me/tokens/${encodeURIComponent(element.dataset.token ?? "")}`);
        myTokens = null;
        await loadTokens();
        return;
      case "step":
        jogStep = Number(element.dataset.step ?? "10");
        patch(route());
        return;
      default:
        break;
    }

    const m = machineForAction(element);
    if (!m) return;
    const job = m.current;
    switch (action) {
      case "start":
        if (job) await post(`/api/v1/jobs/${encodeURIComponent(job.id)}/start`);
        break;
      case "pause":
        if (job) await post(`/api/v1/jobs/${encodeURIComponent(job.id)}/pause`);
        break;
      case "resume":
        if (job) await post(`/api/v1/jobs/${encodeURIComponent(job.id)}/resume`);
        break;
      case "stop":
        if (job) await post(`/api/v1/jobs/${encodeURIComponent(job.id)}/stop`);
        break;
      case "unload":
        if (job) await post(`/api/v1/jobs/${encodeURIComponent(job.id)}/unload`);
        else await post(`/api/v1/machines/${encodeURIComponent(m.id)}/unload`);
        break;
      case "skip":
        if (job) await post(`/api/v1/jobs/${encodeURIComponent(job.id)}/skip`);
        break;
      case "cancel": {
        const id = element.dataset.job;
        if (id) await post(`/api/v1/jobs/${encodeURIComponent(id)}/cancel`);
        break;
      }
      case "jog": {
        const dx = Number(element.dataset.dx ?? "0") * jogStep;
        const dy = Number(element.dataset.dy ?? "0") * jogStep;
        await post(`/api/v1/machines/${encodeURIComponent(m.id)}/jog`, { dx, dy });
        break;
      }
      case "home":
        await post(`/api/v1/machines/${encodeURIComponent(m.id)}/home`);
        break;
      case "connect":
        await post(`/api/v1/machines/${encodeURIComponent(m.id)}/connect`);
        break;
      case "disconnect":
        await post(`/api/v1/machines/${encodeURIComponent(m.id)}/disconnect`);
        break;
      case "lock":
        await post(`/api/v1/machines/${encodeURIComponent(m.id)}/lock`, { message: "Machine is being serviced" });
        break;
      case "unlock":
        await api(`/api/v1/machines/${encodeURIComponent(m.id)}/lock`, { method: "DELETE" });
        break;
      default:
        return;
    }
    await refresh();
  } catch (error) {
    handleError(error);
  }
}

async function boot(): Promise<void> {
  const url = new URL(location.href);
  const token = url.searchParams.get("token");
  if (token) {
    url.searchParams.delete("token");
    history.replaceState(null, "", `${url.pathname}${url.search}${url.hash}`);
  }
  let status: { complete: boolean; min_password: number };
  try {
    status = await api<{ complete: boolean; min_password: number }>("/api/v1/setup");
  } catch {
    showLogin("Cannot reach the server.");
    return;
  }
  if (!status.complete) {
    showSetup(status.min_password, token);
    return;
  }
  try {
    await api<Me>("/api/v1/me");
  } catch (error) {
    showLogin(error instanceof Unauthorized ? "" : "Cannot reach the server.");
    return;
  }
  await startSession();
}

document.addEventListener("click", (event) => {
  const target = event.target as HTMLElement | null;
  const element = target?.closest<HTMLElement>("[data-action]");
  if (!element) return;
  const action = element.dataset.action;
  if (!action) return;
  if (element instanceof HTMLInputElement && element.type === "checkbox") {
    // Let the box toggle; stopping here keeps the card link from opening.
    event.stopPropagation();
  } else {
    event.preventDefault();
  }
  void act(action, element);
});

window.addEventListener("hashchange", () => update(true));

$<HTMLFormElement>("#login-form").addEventListener("submit", (event) => {
  event.preventDefault();
  const error = $<HTMLElement>("#login-error");
  error.textContent = "";
  void post("/api/v1/auth/login", {
    username: $<HTMLInputElement>("#username").value.trim(),
    password: $<HTMLInputElement>("#password").value
  })
    .then(() => startSession())
    .catch((reason: unknown) => {
      if (reason instanceof Unauthorized) error.textContent = "Wrong username or password.";
      else error.textContent = reason instanceof Error ? reason.message : "Could not reach the server.";
    });
});

$<HTMLFormElement>("#setup-form").addEventListener("submit", (event) => {
  event.preventDefault();
  const error = $<HTMLElement>("#setup-error");
  error.textContent = "";
  const password = $<HTMLInputElement>("#setup-password").value;
  if (password !== $<HTMLInputElement>("#setup-confirm").value) {
    error.textContent = "The two passwords do not match.";
    return;
  }
  void post("/api/v1/setup", {
    token: $<HTMLInputElement>("#setup-token").value.trim(),
    username: $<HTMLInputElement>("#setup-username").value.trim(),
    password
  })
    .then(() => startSession())
    .catch((reason: unknown) => {
      error.textContent = reason instanceof Error ? reason.message : "Could not reach the server.";
    });
});

window.setInterval(() => {
  if (!signedIn) return;
  api("/api/v1/me").catch((error: unknown) => {
    if (error instanceof Unauthorized) showLogin("Session expired. Sign in again.");
  });
}, 60_000);

void boot();

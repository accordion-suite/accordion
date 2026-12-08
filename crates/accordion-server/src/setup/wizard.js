"use strict";

// The claim token lasts until setup ends, so a reload keeps your place.
const TOKEN_KEY = "accordion-setup";
const $ = (id) => document.getElementById(id);

function token() {
  try { return sessionStorage.getItem(TOKEN_KEY); } catch { return null; }
}

function saveToken(value) {
  try { sessionStorage.setItem(TOKEN_KEY, value); } catch { /* the page still works until it's reloaded */ }
  memoryToken = value;
}

let memoryToken = token();

// The path the admin chose after claiming: "new" or "restore". A new
// server has six steps, the sixth on the secure page; a restore has seven.
let path = "new";

const STEPS = [
  "claim", "start",
  "name", "address", "connect", "working", "done",
  "where", "place", "key", "choose", "restoring", "restored",
];

const PROVIDERS = { desec: "deSEC", cloudflare: "Cloudflare" };

function current() {
  return STEPS.map($).find((step) => !step.hidden);
}

function show(id) {
  const step = $(id);
  if (!step.hidden) return;
  for (const other of STEPS) {
    $(other).hidden = other !== id;
  }
  placeOnPath(step);
  placeError();
  // Screen readers start reading the new step from its title.
  step.querySelector("h1").focus();
}

// Fills in "Step 3 of 6" and the dots, which depend on the path.
function placeOnPath(step) {
  const number = Number(step.dataset.step);
  if (!number) return;
  const total = path === "restore" ? 7 : 6;
  step.querySelector(".step-count").textContent = `Step ${number} of ${total}`;
  const dots = step.querySelector(".dots");
  dots.replaceChildren(...Array.from({ length: total }, (_, index) => {
    const dot = document.createElement("span");
    if (index + 1 === number) dot.className = "on";
    return dot;
  }));
}

// The error sits above the step's buttons, where the reader is looking.
function placeError() {
  const step = current();
  const foot = step && step.querySelector(".step-foot, .actions");
  if (foot) foot.before($("error"));
  else if (step) step.append($("error"));
}

function showError(message) {
  placeError();
  $("error").textContent = message;
  $("error").hidden = !message;
}

// Such as "October 22, 2026 at 3:04 AM", in the reader's time zone.
function when(millis) {
  return new Date(millis).toLocaleString(undefined, { dateStyle: "long", timeStyle: "short" });
}

// Such as "1.2 GB".
function size(bytes) {
  const units = ["bytes", "KB", "MB", "GB", "TB"];
  let value = bytes;
  let unit = 0;
  while (value >= 1000 && unit < units.length - 1) {
    value /= 1000;
    unit++;
  }
  return unit === 0 ? `${value} bytes` : `${value.toFixed(1)} ${units[unit]}`;
}

async function api(method, url, body) {
  const headers = { "Content-Type": "application/json" };
  if (memoryToken) headers.Authorization = `Bearer ${memoryToken}`;
  let response;
  try {
    response = await fetch(url, { method, headers, body: body && JSON.stringify(body) });
  } catch {
    throw new Error("Accordion didn't respond. Check that the server is on, then try again.");
  }
  const data = await response.json().catch(() => ({}));
  if (!response.ok) {
    throw new Error(data.error || "Accordion ran into a problem. Try again in a moment.");
  }
  return data;
}

// Forgets the claim once it's expired, so a reload asks for the code again.
function forgetExpired(error) {
  if (error.message.startsWith("This setup page has expired")) {
    saveToken("");
  }
}

// Runs a step's request with its button turned off, and shows what went
// wrong on the step.
async function busy(event, work) {
  event.preventDefault();
  showError("");
  const button = event.submitter;
  if (button) button.disabled = true;
  try {
    await work();
  } catch (error) {
    forgetExpired(error);
    showError(error.message);
  } finally {
    if (button) button.disabled = false;
  }
}

// The server's name, in the preview and wherever a step mentions it.
function showServerName() {
  const name = $("server-name").value.trim();
  $("name-preview").textContent = `Sign in to ${name || "Accordion"}`;
  for (const place of document.querySelectorAll(".server-name")) {
    place.textContent = name || "the server";
  }
}

// A time zone's name as people say it: "America/Argentina/Buenos_Aires"
// is "Buenos Aires, Argentina", under America. The offset helps someone
// whose own city isn't listed.
function timeZoneLabel(zone) {
  const parts = zone.replaceAll("_", " ").split("/");
  const place = parts.length > 1 ? parts.slice(1).reverse().join(", ") : zone;
  try {
    const offset = new Intl.DateTimeFormat("en", { timeZone: zone, timeZoneName: "shortOffset" })
      .formatToParts(new Date())
      .find((part) => part.type === "timeZoneName");
    return offset ? `${place} (${offset.value})` : place;
  } catch {
    return place;
  }
}

// Fills the list once, from the time zones this browser knows, grouped by
// region. It starts on the browser's own, since the person setting up is
// usually where the server is, and a new server's own clock is often on UTC.
// `status` has the one in use, and whether someone already chose it.
function fillTimeZones(status) {
  const list = $("time-zone");
  if (list.options.length || !status.time_zone) return;
  let zones = [];
  let here = "";
  try {
    zones = Intl.supportedValuesOf("timeZone");
    here = new Intl.DateTimeFormat().resolvedOptions().timeZone;
  } catch {
    // An older browser lists none, so the choices are the ones below.
  }
  const chosen = status.time_zone_chosen || !here ? status.time_zone : here;
  const all = [...new Set(["UTC", ...zones, status.time_zone, chosen])].sort();
  const groups = new Map();
  for (const zone of all) {
    const option = new Option(timeZoneLabel(zone), zone, false, zone === chosen);
    const region = zone.includes("/") ? zone.split("/")[0] : "";
    if (!region) {
      list.append(option);
      continue;
    }
    if (!groups.has(region)) {
      const group = document.createElement("optgroup");
      group.label = region;
      groups.set(region, group);
      list.append(group);
    }
    groups.get(region).append(option);
  }
}

function showAddress() {
  const address = $("server-address").value.trim();
  const provider = PROVIDERS[document.querySelector("input[name=provider]:checked").value];
  for (const place of document.querySelectorAll(".address-name")) place.textContent = address;
  for (const place of document.querySelectorAll(".provider-name")) place.textContent = provider;
}

function showProgress(progress) {
  switch (progress.state) {
    case "working":
      $("server-address").value ||= progress.name;
      showAddress();
      show("working");
      setTimeout(refresh, 3000);
      break;
    case "done":
      $("done-link").href = progress.url;
      show("done");
      // Give the address's new DNS record a moment, then move on.
      setTimeout(() => { window.location.href = progress.url; }, 2000);
      break;
    case "failed":
      show("connect");
      showError(progress.error);
      break;
    default:
      show("start");
  }
}

function showRestore(restore) {
  switch (restore.state) {
    case "working": {
      path = "restore";
      const bar = $("restore-progress");
      bar.firstElementChild.style.width = `${restore.percent}%`;
      bar.setAttribute("aria-valuenow", String(restore.percent));
      $("restore-percent").textContent = `${restore.percent}%`;
      show("restoring");
      setTimeout(refresh, 2000);
      break;
    }
    case "done":
      $("restored-named").hidden = !restore.url;
      $("restored-unnamed").hidden = Boolean(restore.url);
      show("restored");
      if (restore.url) {
        $("restored-link").href = restore.url;
        // The server starts again in a few seconds. Give it time, then move on.
        setTimeout(() => { window.location.href = restore.url; }, 15000);
      }
      break;
    case "failed":
      path = "restore";
      show("key");
      showError(restore.error);
      break;
  }
}

function showSnapshots(snapshots) {
  const list = $("snapshots");
  list.replaceChildren();
  snapshots.forEach((snapshot, index) => {
    const label = document.createElement("label");
    label.className = "choice";
    const radio = document.createElement("input");
    radio.type = "radio";
    radio.name = "snapshot";
    radio.value = snapshot.id;
    radio.checked = index === 0;
    const dot = document.createElement("span");
    dot.className = "radio";
    dot.setAttribute("aria-hidden", "true");
    const text = document.createElement("span");
    text.className = "choice-text";
    const title = document.createElement("strong");
    title.textContent = when(snapshot.time);
    text.append(title);
    if (snapshot.size != null) {
      const detail = document.createElement("span");
      detail.textContent = size(snapshot.size);
      text.append(detail);
    }
    label.append(radio, dot, text);
    list.append(label);
  });
  show("choose");
}

async function refresh() {
  try {
    const status = await api("GET", "/api/setup");
    fillTimeZones(status);
    if (status.server_name && !$("server-name").value) {
      $("server-name").value = status.server_name;
      showServerName();
    }
    if (status.restore && status.restore.state !== "not_started"
        && !(status.restore.state === "failed" && path !== "restore")) {
      showRestore(status.restore);
      return;
    }
    if (status.progress) {
      showProgress(status.progress);
      return;
    }
    $("code-field").hidden = !status.code_needed;
    $("code-help").hidden = !status.code_needed;
    $("window-help").hidden = status.code_needed;
    show("claim");
  } catch (error) {
    showError(error.message);
    setTimeout(refresh, 5000);
  }
}

$("claim").addEventListener("submit", (event) => busy(event, async () => {
  const { token: claimed } = await api("POST", "/api/setup/claim", { code: $("code").value });
  saveToken(claimed);
  await refresh();
}));

$("start").addEventListener("submit", (event) => {
  event.preventDefault();
  showError("");
  path = document.querySelector("input[name=start]:checked").value;
  show(path === "restore" ? "where" : "name");
});

// Back goes to the step the button names, without asking the server.
for (const button of document.querySelectorAll("[data-back]")) {
  button.addEventListener("click", () => {
    showError("");
    show(button.dataset.back);
  });
}

// A new server.

$("server-name").addEventListener("input", showServerName);

$("name").addEventListener("submit", (event) => busy(event, async () => {
  await api("POST", "/api/setup/server-name", {
    name: $("server-name").value,
    // Left out if the list couldn't be filled, so the server keeps its own.
    time_zone: $("time-zone").value || undefined,
  });
  showServerName();
  show("address");
}));

$("address").addEventListener("submit", (event) => {
  event.preventDefault();
  showError("");
  showAddress();
  show("connect");
});

$("connect").addEventListener("submit", (event) => busy(event, async () => {
  await api("POST", "/api/setup/address", {
    address: $("server-address").value,
    provider: document.querySelector("input[name=provider]:checked").value,
    token: $("token").value,
  });
  $("token").value = "";
  await refresh();
}));

// Restoring from a backup.

const PLACES = {
  folder: ["Find the backup folder", "The folder you chose when you set up backups."],
  s3: ["Connect to the bucket", "Your storage provider shows these details."],
  sftp: ["Connect to the other computer", "This server has a new key, because the old one is inside the backup."],
  rest: ["Connect to the REST server", "Use the address you gave when you set up backups."],
};

function restoreKind() {
  return document.querySelector("input[name=restore-kind]:checked").value;
}

// Shows the fields for where the backups are. Turning the others off keeps
// their empty, required fields from blocking the form.
$("where").addEventListener("submit", (event) => busy(event, async () => {
  const kind = restoreKind();
  for (const other of Object.keys(PLACES)) {
    const fields = $(`restore-${other}`);
    fields.hidden = fields.disabled = other !== kind;
  }
  [$("place-title").textContent, $("place-lead").textContent] = PLACES[kind];
  show("place");
  if (kind === "sftp" && !$("restore-ssh-key").textContent) {
    const { public_key } = await api("GET", "/api/setup/restore/ssh-key");
    $("restore-ssh-key").textContent = public_key;
  }
}));

$("restore-copy-key").addEventListener("click", async () => {
  try {
    await navigator.clipboard.writeText($("restore-ssh-key").textContent);
    $("restore-copy-key").textContent = "Copied";
  } catch {
    // Clipboard access needs HTTPS, which the wizard doesn't have yet.
    // Select the key so it's one copy away.
    const range = document.createRange();
    range.selectNodeContents($("restore-ssh-key"));
    getSelection().removeAllRanges();
    getSelection().addRange(range);
    showError("Accordion couldn't copy the key, so it's selected for you to copy.");
  }
});

$("place").addEventListener("submit", (event) => {
  event.preventDefault();
  showError("");
  show("key");
});

// Where the backups are, as the server expects it.
function restorePlace() {
  const kind = restoreKind();
  return {
    folder: { kind, path: $("restore-path").value },
    s3: {
      kind,
      endpoint: $("restore-endpoint").value,
      bucket: $("restore-bucket").value,
      key_id: $("restore-key-id").value,
      secret_key: $("restore-secret").value,
    },
    sftp: {
      kind,
      server: $("restore-server").value,
      username: $("restore-username").value,
      folder: $("restore-remote-folder").value,
    },
    rest: {
      kind,
      address: $("restore-address").value,
      username: $("restore-rest-username").value,
      password: $("restore-rest-password").value,
    },
  }[kind];
}

$("key").addEventListener("submit", (event) => {
  // A place that doesn't answer fails after 10 seconds, so a search that
  // runs longer is reading a large or slow backup.
  const line = $("find-progress");
  $("find-progress-text").textContent = "Looking for backups. This usually takes a few seconds.";
  line.hidden = false;
  const later = setTimeout(() => {
    $("find-progress-text").textContent = "Still looking. Over a slow connection, this can take a minute or two.";
  }, 15 * 1000);
  return busy(event, async () => {
    try {
      const { snapshots } = await api("POST", "/api/setup/restore/find", {
        ...restorePlace(),
        recovery_key: $("restore-key").value,
      });
      showSnapshots(snapshots);
    } finally {
      clearTimeout(later);
      line.hidden = true;
    }
  });
});

$("choose").addEventListener("submit", (event) => busy(event, async () => {
  const chosen = document.querySelector("input[name=snapshot]:checked");
  if (!chosen) throw new Error("Choose a backup to restore.");
  await api("POST", "/api/setup/restore", {
    ...restorePlace(),
    recovery_key: $("restore-key").value,
    snapshot: chosen.value,
  });
  $("restore-key").value = "";
  $("restore-secret").value = "";
  await refresh();
}));

refresh();

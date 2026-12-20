"use strict";

const root = document.getElementById("screen");
const host = "https://github.com/ShieldedLabs/crosslink_monolith";
const statuses = {open:"Open goal", conditional:"Conditional", definition:"Definition", proved:"Proved in Lean"};
const states = {pending:"Pending", reviewed:"Reviewed", stale:"Stale"};
const implementations = {none:"No implementation evidence", kernel:"Mathematical model",
                         fixtures:"Fixture comparisons", pilot:"Extracted Rust pilot"};
const classes = {review:"Review root", meaning:"Definition dependency", evidence:"Proof dependency",
                 support:"Supporting declaration", compiler:"Compiler helper",
                 reuse:"Baseline candidate", adapt:"Needs adaptation", historical:"Historical · excluded"};
const kinds = {theorem:"Theorem", def:"Definition", inductive:"Inductive type", ctor:"Constructor", recursor:"Recursor"};
const axes = ["typeDeps","valueDeps","proofDeps"];
const labels = ["Type dependencies","Definition dependencies","Proof dependencies"];
const escapeText = text => String(text).replace(/[&<>"']/g, x =>
    ({"&":"&amp;","<":"&lt;",">":"&gt;",'"':"&quot;","'":"&#39;"}[x]));
const mark = Symbol("html");
const htmlOf = o => Array.isArray(o) ? o.map(htmlOf).join("") :
    o == null || o === false ? "" : o[mark] ?? escapeText(o);
function h(parts, ...values) {
  return {[mark]: parts.reduce((out, part, i) => out + part + htmlOf(values[i]), "")};
}
function put(where, markup) { where.innerHTML = htmlOf(markup); }
const format = n => Number(n).toLocaleString("en-US");
const route = (type, key) => "#" + type + (key ? "/" + encodeURIComponent(key) : "");
const link = (type, key, text=key, css="") => h`<a class="${css}" href="${route(type,key)}">${text}</a>`;
const chip = (kind, label) => h`<span class="badge ${kind}">${label}</span>`;
const state = p => chip(p.formal, statuses[p.formal]);
const mono = t => h`<code>${t}</code>`;
const source = (module, row) => {
  let ref = report.modules[module].path;
  if (row?.line) {
    ref += "#L" + row.line;
    if (row.endLine > row.line) ref += "-L" + row.endLine;
  }
  return host + "/blob/" + report.source + "/pq-fat-pointer/" + ref;
};
const sourceLink = (module, row) => h`<a class="source" href="${source(module,row)}">${module}.lean${row?.line ? " · line " + row.line : ""}</a>`;
const idLink = () => h`<a class="sha" href="${host}/tree/${report.source}/pq-fat-pointer">${report.source.slice(0,10)}</a>`;
const declLink = name => link("lean",name,mono(name));
const joinWords = list => list.map((item,i) => [i ? ", " : "", item]);
const groups = new Map();
const read = async path => {
  const res = await fetch(path);
  if (!res.ok) throw Error("Unable to load " + path);
  return res;
};
let report, items, names, byName, chunks, indexReady;
let sequence = 0;
const listState = {
  questions:{q:"",formal:"",area:"",human:"",page:0},
  declarations:{q:"",type:"",use:"",module:"",page:0}
};
function getIndex() {
  if (!indexReady) indexReady = read("names.json").then(r => r.json()).then(data => {
    if (data.names.length !== report.summary.distinct) throw Error("The declaration count differs from the register.");
    names = data.names;
    byName = new Map(names.map(item => [item[0],item]));
    chunks = data.chunks;
  });
  return indexReady;
}
async function hash(text) {
  if (!globalThis.crypto?.subtle) return null;
  const raw = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(text));
  return Array.from(new Uint8Array(raw), byte => byte.toString(16).padStart(2,"0")).join("");
}
async function lookup(name) {
  await getIndex();
  const pos = byName.get(name);
  if (!pos) throw Error("Unknown Lean declaration.");
  const digest = chunks[pos[4]];
  if (!/^[\da-f]{64}$/.test(digest)) throw Error("Invalid term reference.");
  if (!groups.has(digest)) {
    if (groups.size >= 16) groups.delete(groups.keys().next().value);
    groups.set(digest, read("terms/" + digest + ".json").then(r => r.text()).then(async text => {
      const value = await hash(text);
      if (value && value !== digest) throw Error("The displayed terms differ from the indexed file.");
      return JSON.parse(text);
    }));
  }
  const row = (await groups.get(digest))[pos[5]];
  if (row.name !== name || row.module !== pos[1] || row.kind !== pos[2]) throw Error("Incorrect declaration index.");
  const result = await hash('["blincs-lean-v1","statement",' + row.kernelJson + ']');
  if (result && result !== row.sha256) throw Error("The canonical expression differs from its recorded hash.");
  return {...row, checked:Boolean(result), usage:pos[3]};
}

function heading(label, title, summary, right=null) {
  return h`<div class="page-heading"><div><p class="overline">${label}</p>
    <h1>${title}</h1><p class="lede">${summary}</p></div>${right}</div>`;
}
function openList(rows) {
  return h`<div class="questions">${rows.map(([id,p]) => h`
    <a class="question" href="${route("question", id)}">
      <span class="qid">${id}</span><span class="question-desc"><b>${p.title}</b><span>${p.question}</span></span>
      <span class="q-status">${state(p)}<span>Human review · ${states[p.human]}</span></span>
    </a>`)}</div>`;
}
function overview() {
  const open = items.filter(([,p]) => p.formal === "open");
  const pending = items.filter(([,p]) => p.human !== "reviewed").length;
  const stage = ([id,label,text]) => {
    const p = report.packets[id];
    return h`<a class="stage" href="${route("question",id)}">
      <span class="stage-symbol ${p.formal}" aria-hidden="true"></span>
      <span><b>${label}</b><span>${text}</span></span>
      ${state(p)}
    </a>`;
  };
  return h`<section class="lead">
    <div class="introduction">
      <p class="overline">BLINCS-128 · Design review</p>
      <h1>Flat proof<br>verification</h1>
      <p class="lede">Lean can check the roster, stake and raw signatures behind a vote. Security of the compact proof and correctness of the production verifier remain open.</p>
      <div class="actions"><a href="#questions" class="button">Review ${items.length} questions</a>
        <a href="manual/" class="alt-button">Read the manual</a></div>
    </div>
    <div class="map">
      <div class="map-title">Which claims hold?</div>
      ${[
        ["SEC-02","Compact proof","Knowledge of all required signatures"],
        ["IMP-04","Production verifier","Agreement on acceptance and rejection"],
        ["HASH-04","Disclosed witness","Ordered BLAKE3 calls and vote validity"],
        ["IMP-01","Roster admission","Independent Lean and extracted Rust"]
      ].map(stage)}
      <div class="map-note">Checked code ${idLink()} · Recursion excluded</div>
    </div>
  </section>
  <div class="section-heading"><div><p class="overline">Unresolved obligations</p>
    <h2>${open.length} open goals</h2></div><p>${pending} of ${items.length} questions still need human review.</p></div>
  ${openList(open)}
  <section class="reading">
    <article><p class="overline">Application</p><h2>What does a vote prove?</h2>
      <p>Every marked position must have a signature for the same precommit. Every roster member counts towards total stake. Exactly two thirds falls short.</p>
      ${link("question","APP-04","Read the validity rule")} · ${link("question","APP-06","Signed examples")}</article>
    <article><p class="overline">Implementation</p><h2>What does Rust check?</h2>
      <p>The extracted pilot decides whether a roster prefix is admissible. A positive offset leaves the roster commitment, hint contents and proof suffix unauthenticated.</p>
      ${link("question","ENC-02","See the byte boundary")} · ${link("lean","Admission.agree","Agreement theorem")}</article>
  </section>
  <div class="section-heading"><div><p class="overline">Check the record</p><h2>Explore the evidence</h2></div></div>
  <div class="resources"><a href="#declarations"><b>Lean declarations</b><span>Search ${format(report.summary.distinct)} names, including internal helpers and historical modules.</span></a>
    <a href="#evidence"><b>Kernel replay and tests</b><span>Inspect the exact scope, dependencies, fixtures and remaining assumptions.</span></a>
    <a href="manual/"><b>Technical manual</b><span>Follow the byte layout, signing equations, trust boundaries and review questions.</span></a></div>`;
}

function dropdown(id,title,opts,value) {
  return h`<label class="select"><span>${title}</span><select name="${id}">
    <option value="">All</option>${Object.entries(opts).map(([k,v]) =>
      h`<option value="${k}" ${k === value ? "selected" : ""}>${v}</option>`)}
    </select></label>`;
}
const sameOptions = keys => Object.fromEntries([...new Set(keys)].sort().map(k => [k,k]));
const filterMatch = (filter, value) => !filter || filter === value;
const hasWords = (words,text) => words.every(word => text.toLowerCase().includes(word));
function pickRows(list, state) {
  const words = state.q.toLowerCase().split(/\s+/).filter(Boolean);
  return list === "questions" ? items.filter(([id,p]) =>
    filterMatch(state.formal,p.formal) && filterMatch(state.area,p.area) && filterMatch(state.human,p.human)
      && hasWords(words, [id,p.title,p.question,p.area,p.meaning,p.limit,...p.roots,...p.trust].join(" ")))
    : names.filter(([name,module,kind,usage]) =>
      filterMatch(state.type,kind) && filterMatch(state.use,usage) && filterMatch(state.module,module)
        && hasWords(words, name + " " + module));
}
const perPage = 35;
function listPage(kind) {
  const question = kind === "questions";
  const model = listState[kind];
  const current = pickRows(kind,model).length;
  const head = question ?
    heading("Review register","Review questions",
      "Open goals appear first. Formal status, implementation evidence and human review are tracked separately.") :
    heading("Declaration browser","Lean declarations",
      "Inspect the exact statement, dependencies and source of any declaration. Historical entries are excluded from flat verification.");
  const extra = question ? [
      dropdown("formal","Formal status",statuses,model.formal),
      dropdown("area","Area",sameOptions(items.map(([,p])=>p.area)),model.area),
      dropdown("human","Human review",states,model.human)]
    : [dropdown("type","Kind",kinds,model.type),
       dropdown("use","Review role",classes,model.use),
       dropdown("module","Module",sameOptions(Object.keys(report.modules)),model.module)];
  return h`${head}<form id="filters" class="filters" role="search">
    <label class="query"><span>Search ${question ? "questions" : "declarations"}</span>
      <input type="search" name="q" autocomplete="off" placeholder="${question ? "Question, ID or Lean name" : "Name or module"}" value="${model.q}"></label>
    ${extra}<button type="button" id="clear" class="small">Reset</button>
  </form>
  <div id="matches" class="summary" role="status">${format(current)} results</div>
  <div id="results"></div>`;
}
function declarationTable(rows) {
  return h`<div class="declaration-rows">${rows.map(([key,module,kind,usage,,,,local]) =>
    h`<a class="declaration" href="${route("lean",key)}"><code>${key}</code>
    <span>${module}</span><span>${kinds[kind]}${local ? " · Private" : ""}</span><span>${classes[usage]}</span></a>`)}</div>`;
}
function enableList(kind) {
  const form = document.querySelector("#filters");
  const results = document.getElementById("results");
  const matches = document.getElementById("matches");
  const model = listState[kind];
  const question = kind === "questions";
  function renderList() {
    const rows = pickRows(kind,model);
    const pages = Math.max(Math.ceil(rows.length/perPage),1);
    model.page = Math.min(model.page,pages-1);
    const first = model.page * perPage;
    const batch = rows.slice(first,first+perPage);
    matches.textContent = rows.length ? (pages > 1 ? format(first+1) + "–" + format(first+batch.length) + " of " : "") + format(rows.length)
      + (question ? " questions" : " declarations") : "No results";
    if (!batch.length) {
      put(results,h`<div class="empty">No items match these filters. <button type="button" data-reset>Clear filters</button></div>`);
      return;
    }
    const bar = pages > 1 ? h`<div class="pager">
      <button type="button" data-dir="-1" ${model.page === 0 && "disabled"}>Previous</button>
      <span>Page ${model.page+1} of ${pages}</span>
      <button type="button" data-dir="1" ${model.page === pages-1 && "disabled"}>Next</button></div>` : "";
    const info = !question && model.module ? report.modules[model.module] : null;
    put(results,h`${info && h`<p class="module-detail"><b>${sourceLink(model.module)}</b> · ${info.detail}</p>`}
      ${bar}${question ? openList(batch) : declarationTable(batch)}${bar}`);
  }
  function update() {
    Object.assign(model,Object.fromEntries(new FormData(form)),{page:0});
    renderList();
  }
  function reset() {
    form.querySelectorAll("input,select").forEach(el => el.value = "");
    update();
    form.elements.q.focus();
  }
  form.addEventListener("input",update);
  form.addEventListener("submit",event => { event.preventDefault(); update(); });
  document.getElementById("clear").addEventListener("click",reset);
  results.addEventListener("click",event=>{
    const button=event.target.closest("button");
    if (!button) return;
    if (button.hasAttribute("data-reset")) reset();
    if (button.hasAttribute("data-dir")) {
      const direction = button.dataset.dir;
      model.page += Number(direction);
      renderList();
      matches.scrollIntoView({block:"start"});
      const active = results.querySelector('button[data-dir="'+direction+'"]:not(:disabled)') ||
        results.querySelector("button:not(:disabled)");
      active?.focus({preventScroll:true});
    }
  });
  renderList();
}
function constants(keys, summary="Declarations") {
  if (!keys.length) return h`<p>None</p>`;
  return h`<ul class="constant-list" aria-label="${summary}">${keys.map(key => {
    const item = byName.get(key);
    return h`<li>${item ? h`<a href="${route("lean",key)}"><code>${key}</code><small>${kinds[item[2]]} · ${item[1]}</small></a>` : mono(key)}</li>`;
  })}</ul>`;
}
function boundaries(keys) {
  return h`<dl class="definitions">${keys.map(k => h`<div><dt>${k}</dt><dd>${report.trust[k]}</dd></div>`)}</dl>`;
}
function tagValues(values) {
  return h`<dl class="fields">${values.map(([k,v]) => h`<div><dt>${k}</dt><dd>${v}</dd></div>`)}</dl>`;
}
const codeBlock = (title,code,css="") => h`<div class="codeblock ${css}"><div class="code-title"><span>${title}</span>
  <button type="button" class="copy" data-copy="code">Copy</button></div><pre tabindex="0"><code>${code}</code></pre></div>`;
function statement(view) {
  const body = view.value ? codeBlock("Definition",view.value) : null;
  const constructors = view.kind === "inductive" ? view.valueDeps.filter(name => byName.get(name)?.[2] === "ctor") : [];
  return h`<section class="expression">
    <div class="kind-line"><span>${kinds[view.kind]}</span> ${sourceLink(view.module,view)}</div>
    <h3>${declLink(view.name)}</h3>
    ${codeBlock("Elaborated type",view.type)}${body}
    ${constructors.length>0 && h`<h4>Constructors</h4>${constants(constructors,"Constructors")}`}
  </section>`;
}
function evidenceFor(p) {
  return h`<div class="evidence-card"><h3>Review status</h3>
    ${tagValues([["Formal statement",state(p)],["Implementation",implementations[p.implementation]],
      ["Human review",chip(p.human, states[p.human])],["Checked source",idLink()]])}
    ${p.reviewedBuild === "changed" && h`<p class="warning">The build evidence has changed since semantic review.</p>`}
    ${p.human === "stale" && h`<p class="warning">The meaning or assumptions have changed since review.</p>`}
    <p class="subtle">A human review covers the wording and assumptions of a claim. It cannot close an open goal.</p>
  </div>`;
}
function reviewHistory(p) {
  const assigned = report.people.filter(person=>person.packets.includes(p.id));
  return h`<details><summary>Human review history · ${p.history.length} records</summary>
    ${assigned.length ? h`<p>Designated reviewers include ${joinWords(assigned.map(person=>
      h`<a href="${person.appointment}">${person.name}</a>`))}.</p>` : h`<p>No reviewer has been designated for this question.</p>`}
    ${p.history.map(item=>h`<article><h4>${item.date} · ${item.person} · ${item.decision}</h4>
      <p>${item.note}</p><a href="${item.record}">Review record</a>
      ${tagValues([["Source",mono(item.source)],["Meaning",mono(item.meaning)],["Evidence",mono(item.evidence)]])}</article>`)}
  </details>`;
}
async function question(id) {
  const stored = Object.hasOwn(report.packets,id) && report.packets[id];
  if (!stored) throw Error("This review question is absent from the current register.");
  const p = {...stored,id};
  const row = await lookup(p.roots[0]);
  const next = items[(items.findIndex(([key]) => key === id)+1)%items.length];
  return h`<section class="detail">
    <div class="trail">${link("questions",null,"Review questions")}<span>/</span>${id}<span>·</span>${p.area}</div>
    <div class="split">
      <div class="principal">
        <h1>${p.title}</h1>
        <p class="big-question">${p.question}</p>
        <p>${p.meaning}</p>
        <div class="note"><h3>Scope and limits</h3><p>${p.limit}</p></div>
      </div>
      ${evidenceFor(p)}
    </div>
    <h2>Primary Lean declaration</h2>${statement(row)}
    ${p.roots.length>1 && h`<h2>Related declarations</h2>${constants(p.roots.slice(1))}`}
    <h2>Assumptions to review</h2>${boundaries(["foundation",...p.trust])}
    <h2>Review record</h2>
    ${reviewHistory(p)}
    <details><summary>Fingerprints and dependencies</summary>
      <p>The meaning includes the named roots, reachable definitions and assumptions. The evidence also covers proof terms, pinned inputs and recorded checks.</p>
      ${tagValues([["Meaning",mono(p.meaningHash)],["Build evidence",mono(p.evidenceHash)],
        ["Meaning dependencies",format(p.semanticCount) + " declarations including roots"],
        ["With proof dependencies",format(p.evidenceCount) + " declarations including roots"],
        ["Lean axioms",p.axioms.join(", ")||"None"]])}
    </details>
    <div class="next">${link("questions",null,"All questions")}${link("question",next[0],"Next · " + next[0] + " " + next[1].title)}</div>
  </section>`;
}

function dependencies(row) {
  const records = axes.map((field,i) => {
    const deps = [...new Set(row[field])].filter(dep=>dep!==row.name);
    if (!deps.length) return "";
    const local = deps.filter(dep=>byName.has(dep)).sort();
    const external = deps.filter(dep=>!byName.has(dep)).sort();
    return h`<details><summary>${labels[i]} · ${format(deps.length)}</summary>
      ${local.length>0 && constants(local)}
      ${external.length>0 && h`<h4>Imported library declarations</h4>
        <ul class="constant-list">${external.map(key => h`<li><div><code>${key}</code><small>${row.external[key]}</small></div></li>`)}</ul>`}
      </details>`;
  });
  return h`${records}
    <details><summary>Local declarations using this name · ${format(row.usedBy.length)}</summary>
      ${constants(row.usedBy)}
    </details>`;
}
function roleLabel(row) {
  if (row.partial) return "Compiler-generated helper. Excluded from the logical claims.";
  if (row.usage==="historical") return "Historical declaration. Excluded from the flat verification claims.";
  if (row.usage==="adapt") return "Baseline work requiring adaptation. Excluded from the current review claims.";
  if (row.usage==="reuse") return "A potential reuse candidate from the baseline. No coverage is inferred from its presence.";
  return report.modules[row.module].detail;
}
async function declaration(name) {
  const d = await lookup(name);
  const reviews = items.filter(([,p]) => p.roots.includes(name));
  const parent = d.congruenceFor || d.equationFor;
  const other = d.alsoIn||[];
  const fields = [
    ["Module",sourceLink(d.module,d)],["Review role",classes[d.usage]],
    ["Visibility", d.private ? "Private" : d.line ? "Public" : "Generated"],
    ["Axioms",d.axioms.join(", ")||"None"],
    ["Checked source",idLink()]
  ];
  const origin = parent ? h`<p>Generated for ${byName.has(parent) ? declLink(parent) : mono(parent)}.
    Also emitted in ${joinWords(other.map(mod=>sourceLink(mod)))}.</p>` : null;
  const matches = reviews.map(([id,p]) => link("question",id,id+" · "+p.title));
  return h`<section class="detail">
    <div class="trail">${link("declarations",null,"Lean declarations")}<span>/</span>${d.module}</div>
    <div class="detail-heading"><p class="overline">${kinds[d.kind]}</p>
    <h1 class="declaration-name">${d.name}</h1></div>
    <div class="split"><div class="principal">
      <p>${roleLabel(d)}</p>${origin}
      ${reviews.length>0 && h`<h3>Named in the register</h3><ul class="review-links">${matches.map(text=>h`<li>${text}</li>`)}</ul>`}
    </div>
    <div class="evidence-card">${tagValues(fields)}</div></div>
    ${statement(d)}
    <h2>Dependency graph</h2>
    <p class="subtle">Direct edges include local helpers and imported declarations. A theorem’s proof dependencies contribute to its build evidence.</p>
    ${dependencies(d)}
    <h2>Canonical expression</h2>
    <p>This compact representation preserves binder structure and all integer literals. The readable Lean text uses a pretty printer.</p>
    ${tagValues([["Statement SHA-256",mono(d.sha256)],
      ...(d.proofSha256 ? [["Proof SHA-256",mono(d.proofSha256)]] : [])])}
    <p class="subtle">${d.checked ? "The browser recomputed the statement fingerprint and matched the exported record. This checks the displayed data. Only Lean checks the proof." :
      "The browser cannot compute a local digest in this context. Use the pinned source and official kernel replay."}</p>
    <details><summary>Inspect the exported kernel expression</summary>
      <p>The array records the name, kind, universes, safety flags, type and definition. For a theorem the proof has a separate fingerprint.</p>
      ${codeBlock("Canonical JSON",d.kernelJson,"canonical")}
      <p><a href="${host}/blob/${report.source}/pq-fat-pointer/verification/inventory/README.md">Expression encoding</a></p>
    </details>
    <div class="next">${link("declarations",null,"All declarations")}${sourceLink(d.module,d)}</div>
  </section>`;
}

function evidence() {
  const c = report.checked;
  const base = report.original;
  const s = report.summary;
  const ex = c.extraction.profile;
  const repo = host + "/tree/" + report.source + "/pq-fat-pointer";
  const table = [
    ["Official Lean",c.kernel[0]+" · "+c.kernel[1]],
    ["Checked source",h`<a href="${repo}">${mono(report.source)}</a>`],
    ["Kernel revision",mono(c.kernel[2])],
    ["Allowed foundational axioms",c.axioms.join(", ")],
    ["Main Lean audit",format(c.formal.audited)+" definitions and theorems in "+c.formal.modules.length+" modules"],
    ["Rust pilot audit",format(c.pilot.audited)+" definitions and theorems in "+c.pilot.modules.length+" modules"],
    ["Joint admission audit",format(c.joint)+" definitions and theorems"],
    ["Inventory",format(s.distinct)+" distinct declarations across "+s.modules+" modules"],
    ["Preserved baseline",format(base.total)+" declarations across "+base.modules+" modules"],
    ["Review roots",format(s.coverage.review)],
  ];
  const data = [
    ["Roster admission",format(c.admission[0])+" cases · "+c.admission[1]+" exact offsets · "+c.admission[2]+" rejections"],
    ["Raw witnesses",c.raw[0]+" cases · "+c.raw[1]+" accepted · "+c.raw[2]+" rejected"],
    ["Full signed votes","Two 1,024-signature batches at heights 10 and 11"],
    ["Batch layout",c.layouts+" additional rejection cases included in the raw witness tests"],
    ["Complete signing vector",format(c.signing.bytes)+" bytes regenerated by Lean, matched and verified"],
    ["Small witness expansion",c.traced+" decoded cases matched the direct Lean check"],
    ["Signature calls",format(c.orderedCalls)+" ordered inputs and outputs from two signatures"],
    ["Wire checks",format(c.wires)+" columns and "+c.corrupted+" corrupted compression rows"],
    ["Rust pilot tests",String(c.rosterTests)]
  ];
  return h`<section class="detail">
    ${heading("Checked source and scope","Replay evidence",
      "The official kernel checked the imported proof closure in a fresh environment. Production verification, proof security and human review remain separate obligations.")}
    <div class="note"><h3>What is still open?</h3>
      <p>Review ${link("question","SEC-01","completeness")}, ${link("question","SEC-03","classical soundness")},
      ${link("question","SEC-04","quantum soundness")}, ${link("question","SEC-02","knowledge extraction")} and
      ${link("question","IMP-04","production verifier correspondence")} before relying on a compact proof.</p></div>
    <h2>Official kernel replay</h2>${tagValues(table)}
    <p>The two Lean projects share one decoded predicate. Audit totals include each project’s local declarations. The searchable inventory counts each name once and also includes types, constructors, recursors and generated helpers.</p>
    <p>Past modules remain visible for context. Historical and recursive results are excluded from flat coverage. A declaration count cannot measure security.</p>
    <h2>Agreement with Rust</h2>${tagValues(data)}
    <p>The two full fixtures exercise raw witness checking. The compact proof verifier still needs an independent implementation and a correspondence proof.</p>
    <details><summary>Named Rust agreement tests · ${c.agreement.length}</summary>
      <p>Some inherited tests exercise historical or recursive components. They are regression checks only.</p>
      <ul>${c.agreement.map(name => h`<li>${mono(name)}</li>`)}</ul></details>
    <h2>Portable Rust extraction</h2>
    <p>Only ${declLink("RustRoster.prefix_len")} was extracted. The model uses immutable input slices and checks admission up to the reserved hint boundary.</p>
    ${tagValues([["Extraction target",mono(ex.target.triple)],["Pointer width",ex.target.pointer_width+" bits"],
      ["Rust toolchain",mono(ex.pins.nightly)],["Charon",mono(ex.pins.charon)],["Aeneas",mono(ex.pins.aeneas)],
      ["Code generation flags",mono(ex.flags.rustc.join(" "))],["Test compiler",mono(c.pins.rustc)],
      ["Source and tool record",h`<a href="${host}/blob/${report.source}/pq-fat-pointer/verification/rust/extraction.toml">Pinned profile</a>`]])}
    <h2>Reproduce the checks</h2>
    <p>Start from the <a href="${host}/tree/formal/blincs-flat/pq-fat-pointer/verification">verification branch</a> and the <a href="${host}/tree/formal/blincs-flat/pq-fat-pointer/verification/rust#reproduce-on-x86-64-linux">extraction prerequisites</a>. Run these commands from <code>pq-fat-pointer</code> with a new directory for the build.</p>
    ${codeBlock("Official replay and register check","./engine/setup.sh\ncd verification\n./rust/extract.sh --install\nrun=$(mktemp -d)\n./check.sh --full --work-dir \"$run/replay\"\npython3 -B -m register \"$run/replay\"")}
    <p>Leap accelerates iteration. The final check uses a clean official Lean build, regenerates the Rust model and runs <code>leanchecker --fresh</code> on the combined imports.</p>
    <details><summary>Source and evidence digests</summary>
      ${tagValues([["Build inputs",mono(c.inputs)],["Preserved declarations",mono(base.digest)],
        ["Current inventory",mono(c.inventory)],["Patched leanVM tree",mono(c.pins.patchedTree)],
        ["Public signing vector",mono(c.signing.fixture)]])}
      <p><a href="register.json" download>Download the full register</a></p>
    </details>
    <h2>Production baseline</h2>
    <p>The earlier Intel benchmark covers the existing v3 flat engine. Register generation checks
    the original files, executable labels, proof digests and medians. The Lean review adds no
    new production measurements.</p>
    ${tagValues([["Source",h`<a href="${host}/tree/${c.baseline.source}/pq-fat-pointer/${c.baseline.profile.source}">Original Intel measurements</a>`],
      ["Measured revision",mono(c.baseline.measured)],
      ["Verified flat runs",String(c.baseline.profile.rows_per_build)],
      ["Median proving",c.baseline.profile.prove_seconds+" s"],
      ["Slowest proving",c.baseline.profile.max_prove_seconds+" s"],
      ["Over five seconds",c.baseline.profile.misses_proving+" proving · "+c.baseline.profile.misses_wall+" wall time"]])}
    <h2>Assumptions and responsibilities</h2>${boundaries(Object.keys(report.trust))}
  </section>`;
}
function title(text) {
  document.title = text + " · Crosslink verification";
}
async function render() {
  const event = ++sequence;
  const [type, part] = location.hash.slice(1).split("/");
  const kind = type || "overview";
  const active = {question:"questions",lean:"declarations"}[kind] || kind;
  for (const a of document.querySelectorAll("#sections a")) {
    if (a.hash === "#" + active) a.setAttribute("aria-current","page");
    else a.removeAttribute("aria-current");
  }
  root.setAttribute("aria-busy","true");
  let result, pageTitle;
  try {
    const key = decodeURIComponent(part || "");
    if (kind==="questions" || kind==="declarations") {
      if (kind==="declarations") await getIndex();
      result=listPage(kind);
      pageTitle=kind==="questions" ? "Review questions" : "Lean declarations";
    } else if (kind==="question") {
      result=await question(key);
      pageTitle=key + " · " + report.packets[key].title;
    } else if (kind==="lean") {
      result=await declaration(key);
      pageTitle=key;
    } else if (kind==="evidence") {
      result=evidence();
      pageTitle="Replay evidence";
    } else if (kind==="overview" || kind==="main") {
      result=overview();
      pageTitle="Flat proof verification";
    } else throw Error("This section is absent from the register.");
    if (event!==sequence) return;
    title(pageTitle);
    put(root,result);
    if (kind==="questions" || kind==="declarations") enableList(kind);
  } catch(error) {
    if (event!==sequence) return;
    put(root,h`<div class="empty" role="alert"><h2>Couldn’t display that entry</h2>
      <p>${error.message}</p>${link("overview",null,"Open the register")} · <a href="manual/">Read the manual</a></div>`);
  }
  root.setAttribute("aria-busy","false");
  document.getElementById("main").focus({preventScroll:true});
  window.scrollTo(0,0);
}
async function copy(event) {
  const button = event.target.closest("[data-copy]");
  if (!button) return;
  const node = button.closest(".codeblock").querySelector("code");
  try {
    await navigator.clipboard.writeText(node.textContent);
    button.textContent="Copied";
  } catch {
    const sel=window.getSelection();
    sel.removeAllRanges();
    sel.selectAllChildren(node);
    button.textContent="Selected";
  }
  setTimeout(()=>{ button.textContent="Copy"; },1800);
}
async function start() {
  report = await (await read("register.json")).json();
  if (report.version !== 1 || !report.checked.full) throw Error("Missing complete verification record.");
  items = Object.entries(report.packets).sort(([a,p],[b,q]) =>
    Number(q.formal==="open")-Number(p.formal==="open") || a.localeCompare(b));
  root.addEventListener("click",copy);
  document.querySelector(".skip").addEventListener("click",e=>{
    e.preventDefault();
    document.getElementById("main").focus();
  });
  addEventListener("hashchange",render);
  await render();
}
start().catch(err=>{
  root.setAttribute("aria-busy","false");
  put(root,h`<div class="empty" role="alert"><p>${err.message}</p>
    <a href="manual/">Read the standalone manual</a></div>`);
});

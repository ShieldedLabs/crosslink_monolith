"use strict";

const root = document.getElementById("screen");
const host = "https://github.com/ShieldedLabs/crosslink_monolith";
const meta = key => document.querySelector('meta[name="'+key+'"]')?.content || "";
const registerDigest = meta("register-sha256");
const reviewRevision = meta("review-revision");
const reviewRef = /^[a-f0-9]{40}$/.test(reviewRevision) ? reviewRevision : "";
const reviewFolder = host + "/tree/" + (reviewRef || "dev") + "/pq-fat-pointer/verification";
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
const designPath = file => host+"/blob/"+progress.revision+"/pq-fat-pointer/verification/"+file;
const studyPath = () => host+"/tree/"+progress.study+"/pq-fat-pointer/verification/protocol/feasibility";
const relayPath = () => host+"/tree/"+progress.relay+"/pq-fat-pointer/verification/protocol/relay";
const accessPath = () => host+"/tree/"+progress.access+"/pq-fat-pointer/verification/protocol/public-access";
const issuedPath = () => host+"/tree/"+progress.revision+"/pq-fat-pointer/verification/protocol/issued-only";
function issuedNote(id) {
  const update=progress.issued.updates[id];
  if (!update) return "";
  const [message,path]=update;
  return h`<div class="issued-note"><strong>M3-08 · Optional extraction study</strong>${message}<br>
    <a href="${host}/blob/${progress.revision}/pq-fat-pointer/${path}">Updated Lean statement</a> ·
    ${link("issued",id,"Read in this browser")} · ${link("rules","M3-08","Try a copy")}</div>`;
}
const issuancePath = () => host+"/tree/"+progress.issuance+"/pq-fat-pointer/verification/protocol/issuance";
let disconnectGraph;
let report, progress, items, names, byName, chunks, indexReady, position, edges, separation, decisions, pairs;
const paths = new Map();
const scopeClasses = {review:"Named for review",meaning:"Type or definition",evidence:"Proof only"};
const edgeLabels = ["Type","Definition","Proof"];
const usableIndex = n => Number.isInteger(n) && n >= 0 && n < names.length;
async function payload(name) {
  const expected = meta(name+"-sha256");
  if (!/^[a-f0-9]{64}$/.test(expected)) throw Error("Missing release digest.");
  const text = await (await read(name+".json")).text();
  const actual = await hash(text);
  if (actual && actual !== expected) throw Error("The "+name+" file does not match this release. Reload the page to fetch the current files.");
  return JSON.parse(text);
}
// A breadth-first search gives one shortest explanation for each local edge.
// For meaning only consider types and definition bodies. For build evidence
// include proof terms as well. Already seen nodes terminate mutual recursion.
function walk(roots, withProofs) {
  const queue = roots.map(key=>position.get(key));
  const visits = new Map(queue.map(i=>[i,null]));
  for (const here of queue) {
    if (!usableIndex(here)) throw Error("Unknown local dependency.");
    const groups=edges[here];
    for (let kind=0; kind < (withProofs ? 3 : 2); ++kind) {
      for (const dest of groups[kind]) {
        if (!visits.has(dest)) {
          visits.set(dest,[here,kind]);
          queue.push(dest);
        }
      }
    }
  }
  return visits;
}
function reviewPaths(id) {
  if (!paths.has(id)) throw Error("Unknown review question.");
  return paths.get(id);
}
function scopeRole(graph,i) {
  return graph.meaning.has(i) ? graph.meaning.get(i)===null ? "review" : "meaning"
    : graph.all.has(i) ? "evidence" : null;
}
function scopeRows(id) {
  const graph=reviewPaths(id);
  // Order by distance from a named declaration within each group.
  return [...graph.meaning.keys(), ...[...graph.all.keys()].filter(i=>!graph.meaning.has(i))]
    .map(i => {
      const result=names[i].slice();
      result[3]=scopeRole(graph,i);
      return result;
    });
}
let sequence = 0;
const listState = {
  questions:{q:"",formal:"",area:"",human:"",page:0},
  examples:{q:"",scope:"",result:"",trace:"",page:0},
  declarations:{q:"",type:"",use:"",module:"",page:0},
  scope:{q:"",type:"",use:"",module:"",page:0,id:""}
};
function getIndex() {
  if (!indexReady) indexReady = payload("names").then(data => {
    if (data.names.length !== report.summary.distinct) throw Error("The declaration count differs from the register.");
    names = data.names;
    byName = new Map(names.map(item => [item[0],item]));
    chunks = data.chunks;
    position = new Map(names.map((item,i) => [item[0],i]));
    edges = data.edges;
    separation = data.separation;
    decisions = data.decisions;
    if (decisions.length!==progress.agreed.length) throw Error("Incomplete design record.");
    pairs = data.pairs;
    if (!Array.isArray(pairs) || !pairs.length || new Set(pairs.map(p=>p.key)).size!==pairs.length ||
        pairs.some(p=>p.samples.length!==2 || p.questions.some(id=>!Object.hasOwn(report.packets,id)))) {
      throw Error("Incomplete test case comparisons.");
    }
    const primary = new Set(decisions.flatMap(row=>row.codes));
    const order = decisions.flatMap(row=>row.codes.concat(row.support));
    if (items.some(([id,p]) => p.formal==="open" && !primary.has(id)) ||
        order.length!==items.length || new Set(order).size!==items.length ||
        order.some(id=>!Object.hasOwn(report.packets,id))) throw Error("Incomplete design brief.");
    if (position.size!==names.length || edges.length!==names.length ||
        edges.some(groups => groups.length!==3 || groups.some(group=>!group.every(usableIndex)))) {
      throw Error("Invalid declaration graph.");
    }
    for (const entry of separation.entries) {
      for (const proofs of [false,true]) {
        const mode = proofs ? entry.all : entry.meaning;
        const graph = walk([entry.name],proofs);
        const modules = new Set([...graph.keys()].map(i=>names[i][1]));
        if (graph.size!==mode.count || modules.size!==mode.modules.length ||
            !mode.modules.every(m=>modules.has(m))) {
          throw Error("The reported uses of "+entry.name+" differ from the declaration graph.");
        }
      }
    }
    for (const [id,p] of items) {
      const meaning=walk(p.roots,false), all=walk(p.roots,true);
      if (meaning.size!==p.semanticCount || all.size!==p.evidenceCount) {
        throw Error("The dependencies of "+id+" differ from the checked register.");
      }
      paths.set(id,{meaning,all});
    }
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
      <span class="q-status">${progress.notes[id] && chip("agreed","Design agreed")}${state(p)}<span>Human audit · ${states[p.human]}</span></span>
    </a>`)}</div>`;
}
function enableEvidenceFilter() {
  const form = root.querySelector("#check-filter");
  const cards = [...root.querySelectorAll(".evidence-levels article")];
  const search = form.elements.namedItem("q");
  const scope = form.elements.namedItem("scope");
  const display = root.querySelector("#check-total");
  const terms = cards.map(card => card.innerText.toLowerCase());
  function filter() {
    const words = search.value.toLowerCase().split(/\s+/).filter(Boolean);
    let count = 0;
    cards.forEach((card,i) => {
      const match = (!scope.value || card.dataset.scope === scope.value)
        && words.every(token => terms[i].includes(token));
      card.hidden = !match;
      if (match) count++;
    });
    display.textContent = count ? count+" of "+cards.length+" evidence entries"
      : "No matching evidence. Try a shorter search or clear the filters.";
  }
  form.addEventListener("submit", event => { event.preventDefault(); filter(); });
  form.addEventListener("input", filter);
  form.addEventListener("change", filter);
  form.querySelector("button").addEventListener("click", () => {
    form.reset();
    filter();
    search.focus();
  });
  filter();
}
function currentStatus() {
  const {updates,metal,modules,declarations,anchors,cases,accepted} = progress.current;
  const ref = progress.revision;
  const evidenceRows = [
    ["Specification", "Two complete flat proofs", "The relay has two flat certificates. The parent must enforce every child check against its own ordered statement. A repeated vote has no additional stake.", "compact/v5/FULL.md", "Read the target"],
    ["Lean model", "The two-child relation", "The checked normalization theorem connects each private opening to a serializable child accepted by the standalone specification. Both inputs must satisfy separate admission and quorum checks.", "compact/v5/declarations.txt#"+anchors.pair, "Inspect the statements"],
    ["Lean model", "Full parent arithmetic and layout", "A separate replay checked "+format(progress.current.fullDeclarations)+" declarations covering where each child’s data goes, how arithmetic weights are combined, which rows feed the Merkle tree and how the Apple matrix counts recover the same projection. This includes the Intel split transform and direct placement of signer operands. Production correspondence is still open. This count includes shared modules.", "recursion/full/REVIEW.md", "Review the twelve questions"],
    ["Rust correspondence", "Recipient and relay", "Lean checks the Charon and Aeneas translation of the Rust parent frame and both caller policies. The parent body still needs a proof that it enforces every required check.", "compact/v5/declarations.txt#"+anchors.parent, "Inspect the contracts"],
    ["Rust correspondence", "Roster commitment", "The translated Rust roster tree computes the Lean digest for every admitted input. The proof covers ordered 56-byte entries, padding and BLAKE3 derive-key for both leaves and branches.", "compact/v5/declarations.txt#"+anchors.digest, "Inspect the hash proof"],
    ["Rust correspondence", "Statement hash", "Lean checks that the translated Rust driver hashes the exact statement, roster and hints in order. The proof covers BLAKE3 blocks that cross slice boundaries, the entire chunk tree and rejection above 1 MiB.", "compact/v5/declarations.txt#"+anchors.seed, "Inspect the seed proof"],
    ["Rust correspondence", "Reading from both ends", "Lean checks how the translated reader takes bytes from either end of a proof. Given a complete sequence of reads within its front budget, the reader returns the intended slices. The proof leaves the choice of reads and the checks on their contents open.", "compact/v5/declarations.txt#"+anchors.cursor, "Inspect the framing proof"],
    ["Rust correspondence", "Scalar and nonce bytes", "The translated reader takes three little-endian words. If the proof ends early, it consumes only complete words. Lean proves the value, the remaining bytes and the 64-bit nonce limit. The grinding hash and the Rust transcript state still need separate proofs.", "compact/v5/declarations.txt#"+anchors.scalar, "Inspect the scalar proof"],
    ["Rust correspondence", "Commitment and path bytes", "The translated reader needs 32 bytes for each root and sibling. Lean proves the byte order, padding of the two root halves, unread suffix and rejection of shorter inputs. Authenticating a path is a separate obligation.", "compact/v5/declarations.txt#"+anchors.root, "Inspect the digest proof"],
    ["Rust correspondence", "Opening the first commitment", "For 1 to 1,024 signers, the translated controller reads the root, draws the prescribed challenges and reads the evaluation. Used with the Lean transcript model, it preserves the entire reference replay or rejection. This theorem covers the first opening.", "compact/v5/declarations.txt#"+anchors.opening, "Inspect the opening proof"],
    ["Rust correspondence", "Every scheduled opening", "For every supported signer count, the Lean schedule can use the translated Rust opening controller at every commitment. It preserves the same events or rejection and the same overall decision. The remaining native instructions still need correspondence proofs.", "compact/v5/declarations.txt#"+anchors.schedule, "Inspect schedule agreement"],
    ["Lean model", "Transcript buffer and hash outputs", "The model checks the three-block buffer, tags, zero padding and rollover. Portable Rust hash operations translated into Lean give the same challenge and chain bytes. The optimized BLAKE3 callback still needs a proof.", "compact/v5/declarations.txt#"+anchors.sponge, "Inspect the transcript proof"],
    ["Rust correspondence", "The 192-byte Rust buffer", "Starting with two digests and any proof suffix, the translated reader uses the actual Rust buffer operations and a portable hash. The first opening returns the same events and remaining bytes as Lean, including on short reads. Later openings require a matching incoming state.", "compact/v5/declarations.txt#"+anchors.buffer, "Inspect the first opening"],
    ["Rust correspondence", "Where grinding writes the nonce", "The prover works on a copy of the transcript. The proof checks that the zero nonce occupies the correct half of the correct block, including when the previous block was full. The search still needs a proof. The modeled reader checks the 17-bit condition.", "compact/v5/declarations.txt#"+anchors.nonce, "Inspect nonce placement"],
    ["Rust correspondence", "From the first byte to the last opening", "The translated buffer operations run throughout the Lean schedule. For every input, this driver returns the same decision as the independent reference. Lean supplies the hash callback and algebra. Proving that native Rust takes the same steps is still open.", "compact/v5/declarations.txt#"+anchors.physical, "Read the agreement theorem"],
    ["Rust correspondence", "Signer count and proof dimensions", "The extracted Rust calculation rejects counts outside 1 through 1,024. For each supported count, Lean checks all six dimensions used to read the proof. The bit decoder also preserves repeated queries and indices crossing a word boundary.", "compact/v5/declarations.txt#"+anchors.geometry, "Read the dimension theorem"],
    ["Rust correspondence", "What each round reads", "The translated Rust code orders the opening challenges, scalar reads and checks in one WHIR phase. Composed with the translated prefix and round arithmetic, the driver agrees with the reference for every input. Lean supplies the count table, outer loops, selected callbacks and equations.", "compact/v5/declarations.txt#"+anchors.controls, "Inspect the composed reader"],
    ["Rust correspondence", "Two passes over the same proof", "The translated reader selects the WHIR query counts, runs the outer loop and keeps the submitted proof suffix for the second pass. With Lean callbacks and equations, the complete driver agrees with the independent verifier for every request.", "compact/v5/declarations.txt#"+anchors.twoPass, "Inspect the combined driver"],
    ["Rust correspondence", "Which signatures enter the equations?", "For each selected roster seat, the translated reader recovers the key and hint in order. Lean proves that the resulting links to the 561 hash calls per signature give the same equation check for every event sequence.", "compact/v5/declarations.txt#"+anchors.pathLink, "Check signer order"],
    ["Rust correspondence", "Checking the 17-bit nonce", "The projected Rust method checks the nonce, updates the transcript and caches one challenge. Lean proves agreement at a valid cursor with space to log a scalar. Finding a nonce during proving remains an open completeness question.", "compact/v5/declarations.txt#"+anchors.nonceCheck, "Inspect the nonce check"],
    ["Rust correspondence", "The first opening on native state", "Lean checks the translated controller with the projected Rust methods on every input length. A short digest leaves the state unchanged. A short evaluation consumes only complete words. A complete opening returns the exact root with matching cursor and scalar log. The hash adapter remains a separate review item.", "compact/v5/declarations.txt#"+anchors.initialRead, "Read the opening theorem"],
    ["Rust correspondence", "A batch that ends early", "For a represented window with enough log space, the translated scalar loop preserves the order of the values it returns and stores. A truncated batch stops at the first error. Its log retains every complete scalar.", "compact/v5/declarations.txt#"+anchors.scalarBatch, "Inspect short reads"],
    ["Rust correspondence", "Challenge order and reuse", "A zero-length request preserves a cached challenge. A positive batch uses it once before drawing fresh challenges. The translated loop matches Lean and preserves the unread bytes and stored records. Successful allocation is a platform assumption.", "compact/v5/declarations.txt#"+anchors.sampleBatch, "Check the challenge loop"],
    ["Rust correspondence", "Shared Merkle siblings", "One translated level pairs neighboring nodes, reads missing siblings from the back and preserves left and right order. With a sorted frontier of at most 226 positions and the stated byte budget, reducing those pairs with the Lean hash gives the expected parents. The full native traversal remains open.", "compact/v5/declarations.txt#"+anchors.merkleLevel, "Check the level theorem"],
    ["Rust correspondence", "What the two passes compare", "The translated equality check compares every scalar, query index, leaf word and sibling in order. The Lean representation retains the full record, including repeated queries. Changing a single stored value changes the comparison.", "compact/v5/declarations.txt#"+anchors.readComparison, "Inspect exact equality"],
    ["Open proofs", "What remains for the native records", "The result for the actual record type is conditional. The first walk must reject or return precisely the record Lean reconstructs. The equation pass must independently reject or return its expected record on the same proof bytes. The complete native callbacks still need proofs.", "compact/v5/declarations.txt#"+anchors.storedPremises, "Read the two premises"],
    ["Lean model", "Replay each child from its own bytes", "The relay recomputes the seed from the statement, roster and hints and reads the submitted proof suffix. An admitted child passes precisely when one event list fits those bytes and satisfies its equations. The caller supplies no transcript.", "compact/v5/declarations.txt#"+anchors.childReplay, "Read the unique replay theorem"],
    ["Lean model", "Bind both votes in order", "The parent claim is equivalent to two independent child decisions in the same order as the two public statements. Each has its own roster and quorum. The recipient only needs the public inputs and parent proof. Circuit enforcement of this relation remains open.", "compact/v5/declarations.txt#"+anchors.orderedClaim, "Inspect the ordered claim"],
    ["Lean model", "Flat prover memory", "For a full batch, the prover keeps the witness bits and recovers pairs of gate inputs as it needs them. Lean proves the four rounds give the same weighted coefficients and zero padding. The Rust implementation, vector instructions and memory safety still need separate proofs.", "compact/storage/declarations.txt#"+progress.current.storageAnchor, "Inspect the four rounds"],
    ["Open proofs", "Flat verifier", "Two contracts remain for the native Rust backend. Starting with the signer count, seed and remaining bytes, the transcript reader must return the same events or rejection as Lean. The algebra must reach the same decision on those events. Lean discharges both contracts for its reference implementation.", "compact/v5/declarations.txt#"+anchors.contracts, "Inspect the contracts"],
    ["Tests", "Six verifier paths", "Independent Lean, the translated Rust driver with four Lean backends, and native Rust agree on "+cases+" identical requests. They accepted "+accepted+" and rejected "+(cases-accepted)+". The cases include a complete single-signer proof and mutations of the hints, commitment and opening. A separately checked list constructor is used for the two most expensive diagnostic paths.", "compact/v5/replay.txt", "Inspect the replay"],
    ["Tests", "Eight complete read logs", "On eight flat proofs, the two native passes and an independent Lean reconstruction agree on every scalar, index, leaf word and sibling. These fixtures include repeated queries, a sparse roster and two full 1,024-signer votes. The logs are private test data.", "compact/v5/cases/storage.sha256", "Check record digests"],
    ["Tests", "Full 2-to-1 prototype", "Three parent vectors cover small, mixed and full votes. Intel and Apple produced identical proof bytes. Separate verification processes accepted the ordered statements and rejected their reversal. These tests exercise the implementation on specific inputs.", "recursion/full/parents.sha256", "Check parent digests"],
    ["Assumptions", "Security bounds remain open", "The target is 160 bits across the system’s lifetime. Both classical and quantum analyses must cover repeated and adaptive use. Honest attribution remains required for every signer. Extraction is optional. Perfect completeness still includes the finite 17-bit nonce search.", "profiles/SUITES.md", "Review the assumptions"],
    ["Trusted platform", "Kernel replay and execution", "For the flat verifier and parent interface, a clean official Lean build checked "+format(declarations)+" declarations in "+modules+" project modules. It excludes Leap’s development cache. The translation tools, compiler, OS, allocation and hardware require separate review. A CPU fallback gives no evidence of Metal execution.", "compact/v5/kernel.sh", "Reproduce the replay"]
  ];
  return h`<section class="current-status">
    ${heading("Current work · Full 2-to-1 recursion","What a parent must prove",
      "The prototype verifies a single proof and two ordered statements against the expected configuration. Each flat proof supplies its own roster and hints inside the circuit.")}
    <div class="boundaries">
      <div><span>Relay input</span><b>2 flat proofs</b><p>Both include their full rosters. No raw signatures needed.</p></div>
      <div><span>Parent circuit</span><b>2 full verifications</b><p>Recompute the transcript, enforce every equation and check each quorum.</p></div>
      <div><span>Recipient input</span><b>1 proof + 476 bytes</b><p>Two public statements of 238 bytes each. The configuration is pinned separately.</p></div>
    </div>
    <p class="status-callout"><strong>Full recursion runs on CPU.</strong> The <a href="${designPath("recursion/full/README.md")}">experimental parent</a> keeps child proofs, rosters and hints out of the recipient’s inputs. Its <a href="../#recursion">measured timings</a> cover two flat children. Proving the entire circuit correct and supporting more votes remain open.</p>
    <div class="actions">${link("rules","recursion","Recursion graph","button")}
      <a class="alt-button" href="${designPath("recursion/REVIEW.md")}">Review record ↗</a></div>
    <div class="section-heading"><div><p class="overline">Evidence by scope</p><h2>What has been checked?</h2></div>
      <p>Source <a href="${host+"/tree/"+ref+"/pq-fat-pointer"}">${mono(ref.slice(0,12))}</a> · <a href="${designPath("compact/v5/check.sh")}">Reproduce</a></p></div>
    <form class="filters check-filter" id="check-filter" role="search" aria-label="Verification evidence">
      <label><span>Search evidence</span>
        <input name="q" type="search" placeholder="Nonce, quorum, Merkle…" autocomplete="off"></label>
      <label><span>Scope</span>
        <select name="scope"><option value="">All evidence</option>
          ${Array.from(new Set(evidenceRows.map(row=>row[0]))).map(kind=>h`<option value="${kind}">${kind}</option>`)}</select></label>
      <button type="button">Clear filters</button>
    </form>
    <p id="check-total" class="summary" role="status"></p>
    <div class="evidence-levels">${evidenceRows.map(([kind,title,body,file,label])=>h`
      <article data-scope="${kind}"><span>${kind}</span><div><h3>${title}</h3><p>${body}</p></div><a href="${designPath(file)}">${label}&nbsp;↗</a></article>`)}</div>
    <div class="section-heading"><div><p class="overline">Human review</p><h2>Requirements and audits</h2></div></div>
    <p>Agreeing a requirement defines the goal. All 58 original declaration audits, nine protocol audits and seven recursive technical audits are pending. The <a href="#rules/lean">Lean dependency graph</a> retains the original statements and proof statuses.</p>
    <details class="current-list"><summary>${Object.keys(updates).length} additional requirements agreed</summary>
      <p>These cover the application, encoding, BLAKE3, signatures, implementations and security arguments. THR-01 is agreed. The v5 candidate uses 64-bit stakes.</p>
      ${Object.entries(updates).map(([id,r])=>h`<article><b>${link("question",id)}</b><div>${r.text} <a href="${designPath("compact/REVIEW.md")+"#L"+r.line}">Decision ↗</a></div></article>`)}
    </details>
    <details class="current-list" id="metal-review"><summary>7 Metal questions pending · Resume at M7-01</summary>
      <p>The <a href="${designPath("metal/PLAN.md")}">Metal verification plan</a> covers nine entry points. The first model covers one dispatch. The seven review bookmarks below remain open.</p>
      ${Object.entries(metal).map(([id,r])=>h`<article>
        <b><a href="${designPath("metal/README.md")+"#"+id.toLowerCase()}">${id}</a></b>
        <div><strong>${r.title}</strong> · Pending<p>${r.question}</p>
        <a href="${designPath("metal/declarations.txt")+"#"+r.anchor}">Lean statements · ${r.anchor}</a></div></article>`)}
    </details>
  </section>`;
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
      <p class="overline">BLINCS-128 · Formal verification</p>
      <h1>BLINCS proof<br>verification</h1>
      <p class="lede">Lean checks the two-child specification, roster traversal and recipient framing under explicit assumptions. The full parent runs on CPU. Its circuit correspondence and end-to-end security remain open.</p>
      <div class="actions"><a href="#current" class="button">Full 2-to-1 recursion</a>
        <a href="#rules" class="alt-button">Dependency graph ↗</a></div>
    </div>
    <div class="map">
      <div class="map-title">Which claims hold?</div>
      ${[
        ["SEC-02","Compact proof","Honest attribution and forwarded proofs"],
        ["IMP-04","Production verifier","Agreement on acceptance and rejection"],
        ["HASH-04","Disclosed witness","Ordered BLAKE3 calls and vote validity"],
        ["IMP-01","Roster admission","Independent Lean and extracted Rust"]
      ].map(stage)}
      <div class="map-note">M2 snapshot ${idLink()} · Recursion excluded from M2</div>
    </div>
  </section>
  <section class="review-summary" aria-label="Review progress">
    <a href="#decision"><span class="overline">M2 · Design</span><b>${progress.agreed.length} decisions agreed</b><span>Application and security requirements →</span></a>
    <a href="#rules"><span class="overline">M3 · Protocol</span><b>${Object.keys(progress.protocol).length} requirements agreed</b><span>Evidence and remaining proofs →</span></a>
    <a href="#questions"><span class="overline">M2 · Declaration audit</span><b>${pending} of ${items.length} pending</b><span>Questions for human reviewers →</span></a>
  </section>
  <a class="current-link" href="#current"><span>Latest review · 64-bit stakes and full 2-to-1 recursion</span><b>Evidence and bookmarks →</b></a>
  <div class="section-heading"><div><p class="overline">M2 · Formal status</p>
    <h2>${open.length} open goals</h2></div><p>Design agreement records what we want to prove.<br>Proofs and human audits are tracked separately.</p></div>
  ${openList(open)}
  <section class="reading">
    <article><p class="overline">Application</p><h2>What does a vote prove?</h2>
      <p>Every marked position must have a signature for the same precommit. Every roster member counts towards total stake. Exactly two thirds falls short.</p>
      ${link("question","APP-04","Read the validity rule")} · ${link("compare","quorum","Compare signed examples")}</article>
    <article><p class="overline">Implementation</p><h2>What does Rust check?</h2>
      <p>The extracted pilot decides whether a roster prefix is admissible. A positive offset leaves the roster commitment, hint contents and proof suffix unauthenticated.</p>
      ${link("compare","full","Compare the two checks")} · ${link("question","IMP-05","Read the split theorem")}</article>
  </section>
  <div class="section-heading"><div><p class="overline">Check the record</p><h2>Explore the evidence</h2></div></div>
  <div class="resources"><a href="#declarations"><b>Lean declarations</b><span>Search ${format(report.summary.distinct)} names, including internal helpers and historical modules.</span></a>
    <a href="#evidence"><b>Kernel replay and tests</b><span>Inspect the exact scope, dependencies, fixtures and remaining assumptions.</span></a>
    <a href="manual/"><b>M2 technical manual</b><span>Read the original byte layout, signing equations and review questions.</span></a></div>`;
}

const questionsByDecision = codes=>codes.map(id=>h`<a href="${route("question",id)}">
  <b>${id}</b><span>${report.packets[id].title}</span>${state(report.packets[id])}</a>`);
const offlineDownload = ()=>h`<a class="offline" download="blincs-review-${report.source.slice(0,10)}.zip"
  href="review-${reviewRef||registerDigest}.zip">Download original M2 worksheets (ZIP)</a>`;

function issuedGuide(key) {
  const id=key || "M3-08";
  const {guide,printedHash}=progress.issued;
  if (!Object.hasOwn(guide,id)) throw Error("Unknown M3-08 reading group.");
  const selected=guide[id];
  const groups=Object.entries(guide);
  const count=groups.reduce((sum,[,g])=>sum+g.items.length,0);
  const directory="protocol/issued-only/";
  const output=designPath(directory+"declarations.txt");
  const lineRange=row=>"#L"+row.line+"-L"+(row.line+row.text.split("\n").length-1);
  const roles={theorem:"Theorem statement",structure:"Structure",def:"Definition"};
  return h`<section class="detail issued-guide" data-group="${id}">
    <div class="trail">${link("rules","M3-08","M3-08")}<span>/</span>Lean review</div>
    <h1>Forwarded certificates</h1>
    <p>${count} statements printed by Lean for an optional extraction argument. The kernel checked
      the proofs under their stated assumptions. The protocol requires honest attribution on every forwarding path. Security bounds remain open.</p>
    <div class="issued-layout">
      <nav class="reading-groups" aria-label="Statements by topic">
        ${groups.map(([key,topic])=>h`<a href="${route("issued",key)}" ${key===id?h`aria-current="page"`:""}>
          <span>${topic.title}</span><small>${topic.items.length}</small></a>`)}
      </nav>
      <article class="issued-topic">
        <div class="graph-pills"><span class="qid">${id}</span>${chip("pending","Human audit pending")}</div>
        <h2>${selected.question}</h2>
        <p>${selected.detail}</p>
        <p class="issued-return">${id==="M3-08"?link("rules",id,"Try a forwarded certificate"):
           link("question",id,"Original M2 question")} ·
           <a href="${issuedPath()}#human-review">Review instructions</a></p>
        ${selected.items.map((row,i)=>h`<details class="printed" ${i===0?"open":""}>
          <summary>${mono(row.name)}</summary>
          <div><a href="${output+lineRange(row)}">Lean output · line ${row.line}</a>
          ${codeBlock(roles[row.kind],row.text)}</div>
        </details>`)}
      </article>
    </div>
    <div class="note">
      <h3>What this page covers</h3>
      <p>These groups supplement the ${link("questions",null,"original M2 register")}.
        They leave its 58 audit records unchanged. Each theorem includes its assumptions.
        Definitions and structures state requirements. They give no security guarantee by themselves.</p>
      <p>${link("declarations",null,"M2 Lean browser")} ·
         <a href="${designPath(directory+"IssuedAudit.lean")}">Lean audit script</a> ·
         <a href="${output}">All printed statements</a> ·
         <a href="${designPath(directory+"replay.txt")}">Replay record</a></p>
      <p>Output SHA-256 <code class="printed-digest">${printedHash}</code></p>
    </div>
  </section>`;
}

function decisionPage() {
  const text = advice=>advice.split("\u0060").map((s,i)=>i%2 ? mono(s) : s);
  return h`<section class="detail brief">
    ${heading("M2 · Application and security contract","Design decisions",
      "The eight decisions were agreed on 20 December 2026. On 21 December the owner agreed the nine protocol requirements and revised the rule for forwarded certificates. Formal proofs and human audits remain separate.")}
    <p><a href="${designPath("profiles/SUITES.md")}">Accepted scope</a> · ${link("rules",null,"Protocol requirements and dependencies")}</p>
    <p>The ${decisions.length} decisions below cover every open goal. Begin with the primary questions.
      Expand the supporting questions for related definitions and proofs. The list covers all ${items.length} questions once.</p>
    <p>${offlineDownload()} · <a href="${reviewFolder}/REVIEW.md">Original M2 brief</a> ·
      ${link("questions",null,"All review questions")} · ${link("examples",null,"Test cases")}</p>
    <ol class="decisions">
      ${decisions.map((d,i)=>h`<li>
        <h2>${d.question}</h2>
        <p>${chip("agreed","Agreed")} ${text(progress.agreed[i])}</p>
        ${d.codes.includes("SEC-02") && h`<p>${link("rules","M3-08","Try a forwarded certificate")} ·
          ${link("issued","M3-08","Read the Lean statements")} · <a href="${issuedPath()}">Optional extraction study</a></p>`}
        <div>${questionsByDecision(d.codes)}
        ${d.support.length>0 && h`<details><summary>Supporting questions (${d.support.length})</summary>
          ${questionsByDecision(d.support)}</details>`}</div>
      </li>`)}
    </ol>
    <div class="note"><h3>Where the decision stops</h3>
      <p>Recursion is tracked in the ${link("rules","recursion","separate graph")}. The proposed protocol still needs proofs, resource bounds and an adoption decision. Only designated people can record human review of a declaration.</p></div>
    <div class="next">${link("questions",null,"Review questions","button")}<a href="manual/">Technical manual</a></div>
  </section>`;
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
const caseGroups = {vote:"Raw vote", admission:"Roster admission"};
const outcomes = {accept:"Valid vote", offset:"Prefix admitted", reject:"Rejected"};
async function getExamples() {
  const model = listState.examples;
  if (model.rows) return;
  const text = await (await read("examples.tsv")).text();
  const digest = await hash(text);
  const c = report.checked;
  if (!/^[a-f0-9]{64}$/.test(c.examplesDigest) || (digest && digest!==c.examplesDigest)) {
    throw Error("The individual examples do not match this release. Reload to fetch the current files.");
  }
  const lines = text.trimEnd().split("\n");
  const header = "scope case statement_bytes input_bytes statement_sha256 input_sha256 expected lean rust public_screen aeneas disclosed_trace roster_bytes hint_bytes body_bytes";
  if (lines.shift()!==header.replaceAll(" ","\t") || lines.length!==c.admission[0]+c.raw[0]) {
    throw Error("Incomplete examples record.");
  }
  const rows = lines.map(line=>{
    const fields=line.split("\t");
    const [scope,name,len,size,statement,input,want,lean,rust,screen,model,trace,...parts]=fields;
    const [roster,hints,body]=parts.map(Number);
    const admitted=scope==="admission" && want!=="reject";
    if (admitted ? (!parts.every(x=>/^(0|[1-9][0-9]*)$/.test(x)) || roster%52 || hints%80 ||
        hints<80 || roster/52>1024 || hints/80>roster/52 ||
        roster+hints!==Number(want) || roster+hints+body!==Number(size)) :
        parts.some(x=>x!=="-")) throw Error("Invalid proof region boundaries.");
    if (fields.length!==15 || !Object.hasOwn(caseGroups,scope) || want!==lean || want!==rust ||
        !["eligible","reject"].includes(screen) || (screen==="reject" && want!=="reject") ||
        (scope==="vote" ? model!=="outside" : ![want,"skipped"].includes(model)) ||
        !["yes","no"].includes(trace)) throw Error("Invalid example result.");
    return {scope,name,len,size,statement,input,want,lean,rust,screen,model,trace,roster,hints,body,
            result:/^[1-9][0-9]*$/.test(want) ? "offset" : want};
  });
  const direct=rows.filter(r=>r.model===r.want);
  if (direct.length!==c.direct[0] || direct.filter(r=>r.want==="reject").length!==c.direct[2] ||
      rows.length!==c.screen[0] || rows.filter(r=>r.screen==="eligible").length!==c.screen[1] ||
      rows.filter(r=>r.result==="offset").length!==c.regions[0] ||
      direct.filter(r=>r.result==="offset").length!==c.regions[1] ||
      rows.filter(r=>r.trace==="yes").length!==c.traced) throw Error("Example counts disagree with this release.");
  model.rows = rows.filter(r=>r.scope==="vote").concat(rows.filter(r=>r.scope==="admission"));
}
function exampleGuide(rows) {
  const votes=rows.filter(r=>r.scope==="vote");
  const eligible=votes.filter(r=>r.screen==="eligible").length;
  const valid=votes.filter(r=>r.want==="accept").length;
  const c=report.checked;
  return h`<div class="example-guide">
    <p>Of ${votes.length} raw votes, <strong>${eligible} passed the public screen</strong>
      and <strong>${valid} had a valid witness</strong>. Use “Rejected later” to see why the header alone is insufficient.</p>
    <p>Lean and native Rust ran on all cases. Aeneas ran directly on ${c.direct[0]} of ${c.admission[0]} roster cases.
      The ${link("lean","Admission.executeParts_agrees","split proof")} covers all representable inputs.
      ${link("compare","full","Compare the two checks on the 1,024-signer fixture")}.</p>
  </div>`;
}
function regions(r) {
  if (r.result!=="offset") return "";
  const used=Number(r.want), count=r.roster/52, signed=r.hints/80;
  const sections=[
    ["Roster",0,r.roster,format(count)+(count===1 ? " member" : " members")+" × 52 B"],
    ["Hints",r.roster,r.hints,format(signed)+(signed===1 ? " signer" : " signers")+" × 80 B"],
    ["Proof body",used,r.body,r.body ? "Returned intact" : "Empty body"]
  ];
  return h`<figure class="byte-map">
    <figcaption><b>Where admission stops</b><span>Offset ${format(used)} of ${format(r.size)} bytes</span></figcaption>
    <svg viewBox="0 0 ${r.size} 16" preserveAspectRatio="none" aria-hidden="true">
      ${sections.map(([,start,length])=>h`<rect x="${start}" y="0" width="${length}" height="16"/>`)}
    </svg>
    <ol>${sections.map(([title,start,length,detail])=>h`<li>
      <b>${title}</b> <span>${format(length)} B</span><small>${detail}</small>
      <code>${length ? "["+format(start)+", "+format(start+length)+")" : "At "+format(start)}</code></li>`)}</ol>
    <p>Only roster admission was checked here. The commitment, hint contents and proof body still
      require authentication. ${link("question","IMP-05","Read the exact split theorem")}.</p>
  </figure>`;
}
function caseKey(row) {
  return row.scope+"-"+row.name;
}
function caseRow(key) {
  const found = listState.examples.rows.find(row=>caseKey(row)===key);
  if (!found) throw Error("This test case is absent from the current register.");
  return found;
}
function compareMenu(selected) {
  return h`<nav class="pair-menu" aria-label="Compare checked examples">
    ${pairs.map(pair=>h`<a href="${route("compare",pair.key)}"
      ${pair.key===selected && h`aria-current="page"`}>${pair.label}</a>`)}
  </nav>`;
}
function rosterExamples(admission, raw) {
  const rows=report.checked.rosters;
  const full=rows.find(r=>r.name==="signed fixture");
  if (!full?.matched || !full.admitted || full.proof!==admission.input || full.size!==Number(admission.size) ||
      full.vote!==raw.name || full.pins!==raw.name || raw.statement!==admission.statement) {
    throw Error("The roster example needs the same statement, proof and raw batch.");
  }
  const admitted=rows.filter(r=>r.admitted).length;
  const matched=rows.filter(r=>r.matched).length;
  const one = r=>{
    const pins=caseRow("vote-"+r.pins), vote=caseRow("vote-"+r.vote);
    if (r.matched && (!r.admitted || vote.result!=="accept" ||
        (r.mode==="fixed" && pins.statement!==vote.statement))) {
      throw Error("Inconsistent result for the caller and the raw vote.");
    }
    return h`<details class="roster-trial" data-trial="${r.name}">
      <summary><span>${r.name}</span>
        <b class="${r.admitted?"pass":""}">${r.admitted?"Admitted":"Rejected"}</b>
        <b class="${r.matched?"pass":""}">${r.matched?"Match":"No match"}</b></summary>
      ${tagValues([
        ["Caller’s statement",link("case",caseKey(pins),pins.name)],
        ["Bitmap policy",r.mode==="fixed" ? "Fixed by caller" : "Taken from submission"],
        ["Raw vote",link("case",caseKey(vote),vote.name)],
        ["Proof buffer",format(r.size)+" bytes"],
        ["Buffer SHA-256",mono(r.proof)],
        ...(r.admitted?[["Roster SHA-256",mono(r.roster)]]:[])
      ])}
    </details>`;
  };
  const sample=rows.filter(r=>r!==full);
  return h`<section class="roster-trials">
    <h2>Do both files name the same members?</h2>
    <p><strong>All ${format(admission.roster)} roster bytes match.</strong> The Lean check takes the keys and stakes
      from the signed batch in order, encodes each member in 52 bytes and compares the result with the proof prefix.
      It also checks the caller’s statement and every selected signature.</p>
    <p>The hash values below identify test files. The check compares the actual bytes.
      The remaining hints and proof body still need verification.</p>
    <p><a href="rosters.tsv" download>Download the ${rows.length} trials (TSV)</a></p>
    <details class="trial-set">
      <summary>Explore ${rows.length} trials · ${admitted} admitted · ${matched} matched</summary>
      <p><strong>Admission</strong> is the Rust pilot’s decision on the statement and proof buffer.
        <strong>Match</strong> is Lean’s combined decision with the raw vote and caller’s requirements.
        Only the signed fixture uses a full proof. The other cases use short test buffers.</p>
      <p>Compare “fixed bitmap” with “submitted bitmap”. The same files give different results
        because the caller chooses whether to require the original signer set.
        ${link("lean","FlatContract.RosterComparison.bitmap_policy","Check the general rule in Lean")}.</p>
      <div class="trial-head" aria-hidden="true"><span>Test</span><span>Admission</span><span>Combined</span></div>
      ${one(full)}${sample.map(one)}
      <p><a href="${host}/blob/${report.source}/pq-fat-pointer/verification/check_application.py">Read the generators and expectations</a>
        · ${link("lean","FlatContract.RosterComparison.fixed_iff","Review the exact roster theorem")}</p>
    </details>
  </section>`;
}
function comparisonPage(pair) {
  const rows=pair.samples.map(sample=>caseRow(caseKey(sample)));
  const [left,right]=rows;
  const shared=left.statement===right.statement ? "Same statement digest" : "Different statement digests";
  const other=left.scope!==right.scope ? "Different input formats" :
    left.input===right.input ? "Same input digest" : "Different input digests";
  const match=rows.every(row=>row.lean===row.rust && row.screen==="eligible");
  if (!match) throw Error("The checked examples disagree with this comparison.");
  return h`<section class="comparison">
    <div class="trail">${link("examples",null,"All test cases")}<span>·</span>${link("evidence",null,"Replay evidence")}</div>
    ${heading("Compare checked examples",pair.title,pair.intro)}
    ${compareMenu(pair.key)}
    <div class="pair-grid">${rows.map((row,i)=>{
      const sample=pair.samples[i];
      const caption=row.result==="offset" ? "Offset "+format(row.want) : outcomes[row.result];
      return h`<article data-case="${caseKey(row)}">
        <div class="pair-result"><span>${caseGroups[row.scope]}</span>
          <strong class="${row.result}">${caption}</strong></div>
        <h2>${sample.caption}</h2><p>${sample.detail}</p>
        <a class="pair-link" href="${route("case",caseKey(row))}"><code>${row.name}</code>
          <span>${format(row.size)} B · View case <span aria-hidden="true">→</span></span></a>
      </article>`;
    })}</div>
    <p class="pair-facts">${shared} · ${other} · Both passed the public screen · Lean and Rust agreed</p>
    <div class="pair-summary"><h2>How to read the results</h2><p>${pair.meaning}</p>
      <p>Open either case for its input digests, decisions and test generator.</p></div>
    ${pair.key==="full" && rosterExamples(left,right)}
    <h2>Questions to review</h2>
    ${openList(pair.questions.map(id=>[id,report.packets[id]]))}
  </section>`;
}
function pairedLinks(relevant) {
  return relevant.length ? h`<p class="paired-links">Compare checked examples
    ${relevant.map(pair=>h`<span> · ${link("compare",pair.key,pair.label)}</span>`)}</p>` : "";
}
function casePage(row) {
  const related = pairs.filter(pair=>pair.samples.some(sample=>caseKey(sample)===caseKey(row)));
  const help = row.scope==="vote" ?
    "This run checked a disclosed batch and the public statement. Compact verification remains open." :
    "This run checked roster admission. A successful offset alone cannot authorise a vote.";
  return h`<section class="case-view">
    <div class="trail">${link("examples",null,"All test cases")}<span>·</span>${link("evidence",null,"Replay evidence")}</div>
    ${heading(caseGroups[row.scope]+" · Checked example",row.name,help)}
    ${pairedLinks(related)}
    ${examplesTable([row],true)}
  </section>`;
}
function examplesTable(rows, expanded=false) {
  return h`<div class="example-list">${rows.map(r=>{
    const prefix = r.scope==="admission";
    const caption = r.result==="offset" ? "Offset "+format(r.want) : outcomes[r.result];
    const length = prefix ? "Proof bytes" : "Raw witness bytes";
    const data = prefix ? "Proof SHA-256" : "Witness SHA-256";
    return h`<details class="example" ${expanded && "open"}>
      <summary><span class="example-grid"><b>${r.name}</b><span>${caseGroups[r.scope]}</span>
        <span>${format(r.size)} B</span><strong>${caption}</strong></span></summary>
      ${regions(r)}
      ${tagValues([["Expected",r.want],["Lean",r.lean],["Native Rust",r.rust],
        ["Public screen",r.screen==="eligible" ? "Eligible" : "Rejected"],
        prefix ? ["Aeneas model",r.model==="skipped" ? "No direct run" : r.model] :
          ["Disclosed hash plan",r.trace==="yes" ? "Compared" : "Outside this case"],
        ["Statement bytes",format(r.len)],[length,format(r.size)],
        ["Statement SHA-256",mono(r.statement)],[data,mono(r.input)]])}
      <p>${!expanded && h`${link("case",caseKey(r),"Link to this case")} · `}
        ${prefix ? link("question","ENC-02","Read the admission rule") :
        link("lean","FlatSpec.Disclosed.checkArrays","See the raw vote checker")} ·
        ${link("question","APP-11","Public screening")} ·
        <a href="${host}/blob/${report.source}/pq-fat-pointer/verification/${prefix ? "check_admission" : "check_application"}.py">Test generator</a></p>
    </details>`;
  })}</div>`;
}
function exampleMatch(key,r) {
  if (key==="screen") return r.screen==="reject";
  if (key==="later") return r.screen==="eligible" && r.want==="reject";
  if (key==="direct") return r.model===r.want;
  if (key==="skipped") return r.model==="skipped";
  return filterMatch(key,r.trace);
}
function pickRows(list, state) {
  const words = state.q.toLowerCase().split(/\s+/).filter(Boolean);
  if (list==="examples") return state.rows.filter(r=>filterMatch(state.scope,r.scope)
    && filterMatch(state.result,r.result) && exampleMatch(state.trace,r)
    && hasWords(words,[r.name,caseGroups[r.scope],r.want,r.statement,r.input,r.size].join(" ")));
  return list === "questions" ? items.filter(([id,p]) =>
    filterMatch(state.formal,p.formal) && filterMatch(state.area,p.area) && filterMatch(state.human,p.human)
      && hasWords(words, [id,p.title,p.question,p.area,p.meaning,p.limit,...p.roots,...p.trust].join(" ")))
    : (list==="scope" ? state.rows : names).filter(([name,module,kind,usage]) =>
      filterMatch(state.type,kind) && filterMatch(state.use,usage) && filterMatch(state.module,module)
        && hasWords(words, name + " " + module));
}
const perPage = 35;
function listPage(kind) {
  const question = kind === "questions";
  const model = listState[kind];
  const current = pickRows(kind,model).length;
  const cases = kind==="examples";
  const head = cases ? h`<div class="trail">${link("evidence",null,"Back to replay evidence")}</div>
    ${heading("Replay evidence","Test cases",
      "Open a successful roster case for the exact proof regions. Raw vote cases check a disclosed witness, including every selected signature.",
      h`<a class="alt-button" href="examples.tsv" download>Download TSV</a>`)}
    ${exampleGuide(model.rows)}${compareMenu("")}` :
    kind === "scope" ? h`<div class="scope-heading"><div class="trail">${link("question",model.id,"Back to "+model.id)}</div>
    ${heading("Review dependencies · "+model.id,report.packets[model.id].title,
      "Start with the named declarations. Type and definition dependencies contribute to the meaning. Proof-only dependencies also contribute to the checked evidence. Select an entry to see the path from this question.")}</div>` : question ?
    heading("M2 · Review register","Review questions",
      h`Open goals appear first. The ${link("decision",null,"design decisions")} are agreed. A pending audit means a reviewer still needs to check the Lean statement and its assumptions.`,
      link("rules","lean","Dependency graph","alt-button")) :
    heading("M2 · Declaration browser","Lean declarations",
      "Search the original M2 statements, dependencies and sources. The revised rule for forwarded certificates has a separate Lean guide.",
      link("issued","M3-08","M3-08 statements","alt-button"));
  const extra = cases ? [dropdown("scope","Check",caseGroups,model.scope),
      dropdown("result","Result",outcomes,model.result),dropdown("trace","Evidence",{
        screen:"Screen rejected", later:"Rejected later", direct:"Aeneas ran", skipped:"Aeneas omitted",
        yes:"Disclosed plan", no:"No plan run"},model.trace)]
    : question ? [
      dropdown("formal","Formal status",statuses,model.formal),
      dropdown("area","Area",sameOptions(items.map(([,p])=>p.area)),model.area),
      dropdown("human","Human audit",states,model.human)]
    : [dropdown("type","Kind",kinds,model.type),
       dropdown("use",kind === "scope" ? "Role in "+model.id : "Review role",kind === "scope" ? scopeClasses : classes,model.use),
       dropdown("module","Module",sameOptions(kind==="scope" ? model.rows.map(row=>row[1]) : Object.keys(report.modules)),model.module)];
  return h`${head}<form id="filters" class="filters" role="search">
    <label class="query"><span>Search ${cases ? "cases" : question ? "questions" : "declarations"}</span>
      <input type="search" name="q" autocomplete="off" placeholder="${cases ? "Case, size or SHA-256" : question ? "Question, ID or Lean name" : "Name or module"}" value="${model.q}"></label>
    ${extra}<button type="button" id="clear" class="small">Reset</button>
  </form>
  <div id="matches" class="summary" role="status">${format(current)} results</div>
  <div id="results"></div>`;
}
function declarationTable(rows,id) {
  return h`<div class="declaration-rows">${rows.map(([key,module,kind,usage,,,,local]) =>
    h`<a class="declaration" href="${route("lean",key)+(id ? "/"+id : "")}"><code>${key}</code>
    <span>${module}</span><span>${kinds[kind]}${local ? " · Private" : ""}</span><span>${(id ? scopeClasses : classes)[usage]}</span></a>`)}</div>`;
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
      + (kind==="examples" ? " cases" : question ? " questions" : " declarations") : "No results";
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
      ${bar}${kind==="examples" ? examplesTable(batch) : question ? openList(batch) : declarationTable(batch,model.id)}${bar}`);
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
async function statement(view) {
  const body = view.value ? codeBlock("Definition",view.value) : null;
  const constructors = view.kind === "inductive" ? view.valueDeps.filter(name => byName.get(name)?.[2] === "ctor") : [];
  const fields=await Promise.all(constructors.map(lookup));
  return h`<section class="expression">
    <div class="kind-line"><span>${kinds[view.kind]}</span> ${sourceLink(view.module,view)}</div>
    <h3>${declLink(view.name)}</h3>
    ${codeBlock("Elaborated type",view.type)}${body}
    ${fields.length>0 && h`<h4>Constructors</h4>
      <p class="subtle">Read the constructor types for the required fields and hypotheses.</p>
      ${fields.map(field=>h`<div class="constructor">${declLink(field.name)}
        ${codeBlock("Constructor type",field.type)}</div>`)}`}
  </section>`;
}
function evidenceFor(p) {
  return h`<div class="evidence-card"><h3>Review status</h3>
    ${tagValues([...(progress.notes[p.id] ? [["Design",chip("agreed","Agreed")]] : []),
      ["Formal statement",state(p)],["Implementation",implementations[p.implementation]],
      ["Human audit",chip(p.human, states[p.human])],["M2 source",idLink()]])}
    ${p.reviewedBuild === "changed" && h`<p class="warning">The build evidence has changed since semantic review.</p>`}
    ${p.human === "stale" && h`<p class="warning">The meaning or assumptions have changed since review.</p>`}
    <p class="subtle">A human review covers the wording and assumptions of a claim. It cannot close an open goal.</p>
    <a class="worksheet" href="worksheets/${registerDigest}/${p.id}.txt"
       download="BLINCS-${p.id}-${report.source.slice(0,10)}.txt">Download M2 worksheet</a>
  </div>`;
}
function reviewHistory(p) {
  const assigned = report.people.filter(person=>person.packets.includes(p.id));
  return h`<details><summary>Human review history · ${p.history.length} records</summary>
    ${assigned.length ? h`<p>Designated reviewers include ${joinWords(assigned.map(person=>
      h`<a href="${person.appointment}">${person.name}</a>`))}.</p>` : h`<p>No reviewer has been designated for this question.</p>`}
    ${p.history.map(item=>h`<article><h4>${item.date} · ${item.person} · ${item.decision}</h4>
      <p>${item.note}</p><a href="${item.record}">Review record</a> ·
      <a href="${host}/blob/${item.release}/pq-fat-pointer/verification/register/register.json">Reviewed register</a>
      ${tagValues([["Review revision",mono(item.release)],["Register SHA-256",mono(item.register)],
        ["Source",mono(item.source)],["Meaning",mono(item.meaning)],["Evidence",mono(item.evidence)]])}</article>`)}
  </details>`;
}
async function question(id) {
  const stored = Object.hasOwn(report.packets,id) && report.packets[id];
  if (!stored) throw Error("This review question is absent from the current register.");
  const p = {...stored,id};
  const related = Object.keys(progress.protocol).filter(k=>progress.protocol[k].related.includes(id));
  const row = await lookup(p.roots[0]);
  const next = items[(items.findIndex(([key]) => key === id)+1)%items.length];
  return h`<section class="detail">
    <div class="trail">${link("questions",null,"Review questions")}<span>/</span>${id}<span>·</span>${p.area}</div>
    <div class="split">
      <div class="principal">
        <h1>${p.title}</h1>
        <p class="big-question">${p.question}</p>
        ${progress.notes[id] && h`<div class="agreed-scope"><h3>Agreed requirement</h3><p>${progress.notes[id]}</p>
          <p><a href="${progress.current.updates[id] ? designPath("compact/REVIEW.md")+"#L"+progress.current.updates[id].line : designPath("profiles/SUITES.md")}">Accepted scope</a>
          ${related.length>0 && h` · ${joinWords(related.map(q=>link("rules",q)))}`}</p></div>`}
        ${issuedNote(id)}
        ${progress.issued.updates[id] ? h`<details class="prior-scope">
          <summary>Original M2 statement and limits</summary>
          <p>The historical register uses the strict rule. The ${link("rules","M3-08","current decision")} requires honest attribution. Extraction is optional.</p>
          <p>${p.meaning}</p><p>${p.limit}</p>
        </details>` : h`<p>${p.meaning}</p>
        <div class="note"><h3>${progress.notes[id] ? "Original M2 scope and limits" : "Scope and limits"}</h3><p>${p.limit}</p></div>`}
        ${pairedLinks(pairs.filter(pair=>pair.questions.includes(id)))}
      </div>
      ${evidenceFor(p)}
    </div>
    <div class="scope-link">
      <div><h2>What does this question depend on?</h2>
        <p>${format(p.roots.length)} named declarations · ${format(p.semanticCount-p.roots.length)} type and definition dependencies · ${format(p.evidenceCount-p.semanticCount)} proof-only dependencies</p>
      </div>${link("rules",id,"View graph","alt-button")}${link("scope",id,"Trace dependencies","button")}</div>
    <h2>${progress.issued.updates[id] ? "Original M2 Lean declaration" : "Primary Lean declaration"}</h2>${await statement(row)}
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
function pathFrom(id, name) {
  const graph=reviewPaths(id);
  let current=position.get(name);
  const visits=graph.meaning.has(current) ? graph.meaning : graph.all;
  if (!visits.has(current)) throw Error("This declaration is outside the selected review question.");
  const path=[];
  while (current!==null) {
    const edge=visits.get(current);
    path.push([names[current][0],edge ? edgeLabels[edge[1]] : "Named"]);
    current=edge ? edge[0] : null;
  }
  return path.reverse();
}
function impact(name, preferred) {
  const index=position.get(name);
  const relevant=items.filter(([id]) => reviewPaths(id).all.has(index));
  const meaning=relevant.filter(([id]) => reviewPaths(id).meaning.has(index));
  const proof=relevant.filter(([id]) => !reviewPaths(id).meaning.has(index));
  if (!relevant.length) return h`<p>No current review question depends on this declaration.</p>`;
  const count = n => n===1 ? "One question" : String(n)+" questions";
  const meaningLabel = meaning.length===0 ? "" :
    count(meaning.length)+(meaning.length===1 ? " includes this declaration in its meaning." : " include this declaration in their meaning.");
  const evidenceLabel = proof.length===0 ? "" :
    count(proof.length)+(proof.length===1 ? " uses it only as proof evidence." : " use it only as proof evidence.");
  const selected=preferred || (meaning.length ? meaning[0][0] : proof[0][0]);
  if (!relevant.some(([id])=>id===selected)) throw Error("Invalid review path.");
  const opt = list => list.map(([id,p])=>h`<option value="${id}" ${selected===id&&"selected"}>${id} · ${p.title}</option>`);
  return h`<section class="impact">
    <h3>Review dependencies</h3>
    <p>${meaningLabel} ${evidenceLabel}</p>
    <label for="impact-choice">Trace from a review question</label>
    <select id="impact-choice">
      ${meaning.length>0 && h`<optgroup label="Meaning">${opt(meaning)}</optgroup>`}
      ${proof.length>0 && h`<optgroup label="Proof only">${opt(proof)}</optgroup>`}
    </select>
    <div id="review-path" aria-live="polite"></div>
    <p class="subtle">A path follows local Lean dependencies from a named declaration. Changes to assumptions, axioms or build inputs can affect other reviews.</p>
  </section>`;
}
function enableImpact(name) {
  const control=document.getElementById("impact-choice");
  if (!control) return;
  const draw=() => {
    const id=control.value;
    const steps=pathFrom(id,name);
    const role=scopeRole(reviewPaths(id),position.get(name));
    put(document.getElementById("review-path"),h`
      <div class="path-actions"><b>${scopeClasses[role]}</b>
        ${link("question",id,"Read "+id)} ${link("scope",id,"All dependencies")}</div>
      <ol class="chain">${steps.map(([key,edge],i)=>h`<li>
        <span>${edge}</span>${i+1===steps.length ? mono(key) :
          h`<a href="${route("lean",key)+"/"+id}">${mono(key)}</a>`}
      </li>`)}</ol>`);
  };
  control.addEventListener("change", () => {
    history.replaceState(null,"",route("lean",name)+"/"+control.value);
    draw();
  });
  draw();
}
async function declaration(name,context) {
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
    ${await statement(d)}
    <h2>Dependency graph</h2>
    ${impact(name,context)}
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

function independence() {
  const scope = (part) => h`<p>${format(part.count)} local declarations in ${joinWords(part.modules.map(m=>sourceLink(m)))}.</p>
    <p>${format(part.external)} imported names from ${joinWords(part.libraries.map(mono))}.</p>`;
  const group = (name) => name.startsWith("FlatContract.RosterComparison.") || name==="Admission.compare_rosters" ? "comparison"
    : name.startsWith("FlatContract.") ? "public" : name.startsWith("FlatSpec.") ? "application"
    : /^(Blake3Chunk|ApplicationHash|Blake3Agreement)\./.test(name) ? "hash"
    : /^(WotsPlacement|WotsAgreement|FatPointer\.Wots)\./.test(name) ? "wots" : "roster";
  const list = (id) => separation.entries.filter(row=>group(row.name)===id).map(row=>h`<details data-origin="${row.name}"><summary>${row.title} · ${format(row.all.count)} local declarations</summary>
      <p>${declLink(row.name)}</p>
      <h4>Types and definitions</h4>${scope(row.meaning)}
      <h4>Including proof dependencies</h4>${scope(row.all)}
    </details>`);
  return h`<section class="independence">
    <h2>What can the caller check first?</h2>
    <p>The ${link("question","APP-11","structural screen and caller comparison")} depend only on public fields and the caller’s pins. They can run without a roster, raw signature, signing history or proof.</p>
    ${list("public")}
    <h2>Are the two roster readers independent?</h2>
    <p>The independent Lean algorithm uses its own declarations and Lean’s prelude. The extracted algorithm uses its generated declarations, Aeneas and the prelude. Neither algorithm depends on the other or calls the roster specification.</p>
    <p>Their correctness proofs meet at the same specification. They share ${separation.shared.length} local declarations from <code>FlatRoster</code> and <code>RosterSpec</code>. The agreement proof uses both results.</p>
    <details><summary>Shared declarations in the two proofs</summary>
      ${constants(separation.shared,"Shared proof dependencies")}</details>
    <p>The direct test adapter builds equivalent input slices for the Aeneas interpreter and invokes both extracted functions. The executable agreement theorem relies on the proof of that conversion. The ${link("examples",null,"test cases")} show which inputs ran directly.</p>
    ${list("roster")}
    <h2>How do the BLAKE3 definitions compare?</h2>
    <p>One definition uses the circuit’s word operations and indexes the blocks. A separate definition uses only Lean’s prelude and consumes the remaining bytes in order. The calculations share no local definitions. Their agreement covers the ${link("question","HASH-07","bounded byte operations")} and ${link("question","HASH-06","compression gates")}.</p>
    ${list("hash")}
    <h2>How are the chain lengths checked?</h2>
    <p>One algorithm places digits in 64 chains. The other calculation checks the positions using binomial sums. The two share no local definitions. The ${link("question","SIG-04","placement theorem")} proves that exactly one list works for each 16-byte node.</p>
    ${list("wots")}
    <h2>What does the raw checker share?</h2>
    <p>The disclosed witness checker uses the application’s signature and hash definitions. The result for ${link("question","HASH-08","direct BLAKE3 answers")} shares the same requests. An independent verifier of compact proofs is still an open goal.</p>
    ${list("application")}
    <h2>Where does the Rust proof stop?</h2>
    <p>In the ${link("compare","full","two-file comparison")}, the extracted Rust model can replace
      the Lean admission reader. The caller, signature and literal member checks remain in Lean.</p>
    ${list("comparison")}
    <p class="subtle">The counts include each named root. The check traces local Lean expressions and records directly referenced imports. It cannot establish independent authorship, validate native code or inspect library internals.</p>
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
    ["Review material",reviewRef ? h`<a href="${reviewFolder}">${mono(reviewRef)}</a>` : "Local preview"],
    ["Register SHA-256",mono(registerDigest)],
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
    ["Public screen",c.screen[0]+" statements · "+c.screen[1]+" eligible · "+c.screen[2]+" rejected"],
    ["Roster admission",format(c.admission[0])+" cases · "+c.admission[1]+" exact offsets · "+c.admission[2]+" rejections"],
    ["Aeneas executions",c.direct[0]+" cases · "+c.direct[1]+" exact offsets · "+c.direct[2]+" rejections"],
    ["Raw witnesses",c.raw[0]+" cases · "+c.raw[1]+" accepted · "+c.raw[2]+" rejected"],
    ["Full signed votes","Two 1,024-signature batches at heights 10 and 11"],
    ["Batch layout",c.layouts+" malformed layouts in the raw witness tests · all rejected"],
    ["WOTS-MT placements",format(c.placements[0])+" comparison rows · "+format(c.placements[1])+" variants rejected"],
    ["Sparse selections",c.sparse[0]+" cases in the raw vote tests · "+c.sparse[1]+" accepted · "+c.sparse[2]+" rejected"],
    ["Complete signing vector",format(c.signing.bytes)+" bytes regenerated by Lean, matched and verified"],
    ["Small witness expansion",c.traced+" decoded cases matched the direct Lean check"],
    ["Signature calls",format(c.orderedCalls)+" ordered inputs and outputs from two signatures"],
    ["Wire checks",format(c.wires)+" columns and "+c.corrupted+" corrupted compression rows"],
    ["Returned regions",format(c.regions[0])+" matched · "+format(c.regions[1])+" direct model comparisons"],
    ["Rust pilot tests",String(c.rosterTests)]
  ];
  return h`<section class="detail">
    ${heading("Checked source and scope","Replay evidence",
      "The official kernel checked the imported proof closure in a fresh environment. Production verification, proof security and human review remain separate obligations.")}
    <div class="note"><h3>What is still open?</h3>
      <p>Review ${link("question","SEC-01","completeness")}, ${link("question","SEC-03","classical soundness")},
      ${link("question","SEC-04","quantum soundness")}, ${link("question","SEC-02","honest signer attribution")} and
      ${link("question","IMP-04","production verifier correspondence")} before relying on a compact proof.</p></div>
    <h2>M3 · Compact protocol</h2>
    <p>${link("rules",null,"All nine protocol requirements")} are agreed. The official Lean kernel replayed the
      <a href="${designPath("protocol/REVIEW.md")}">proposed protocol</a> and five supporting studies from fresh builds.
      The axiom checks covered 530 protocol declarations, 41 in the <a href="${studyPath()}">feasibility study</a>,
      302 in the <a href="${relayPath()}">relay study</a>, 263 in the
      <a href="${accessPath()}">verifier replay study</a>, 513 in the
      <a href="${issuancePath()}">proving request study</a> and ${progress.issued.declarations} in the
      <a href="${issuedPath()}">issuedOnly study</a>.</p>
    <p>${link("issued","M3-08","Inspect the optional extraction study")} or
      ${link("rules","M3-08","try the earlier extraction rule")}. Lean and Rust agreed on ${progress.issued.total} extraction decisions
      across eight public pairs using simulated histories and acceptance flags. These tests compare two possible extraction premises.
      The earlier study tracks honest issuance inside its experiment.
      The verifier always checks the certificate and needs no such record.</p>
    <p>The ${link("issued","SEC-04","inbox theorem")} identifies when the overall extraction guarantees
      coincide. Lean and Rust agreed on
      <a href="${designPath("protocol/issued-only/inbox.tsv")}">${progress.issued.accounting} resource calculations</a>
      for that example. The schedules are synthetic. Physical costs and access to side information
      still need justification in each adversary model.</p>
    <p>Eight pairs of Rust runs produced identical public proofs whether the experiment kept a signed input
      or saw only the public result. With two earlier signed requests covering 896 signers each,
      Lean and Rust reconstructed one 1,024-signer batch. The requests shared 768 signers.
      ${link("rules","M3-08","Explore the overlap")}.</p>
    <p>Using only the public statement and certificate, Lean and Rust agreed on 5,526 verifier events
      across eight proofs. Both rejected 128 framing changes. This comparison covers the public transcript.
      Rust also checked the proof equations.</p>
    <p>${link("rules","M3-07","Honest generation")} still needs a proof that every honest nonce search succeeds.
      ${link("rules","M3-08","Honest attribution")} remains open for every signer, including on relayed copies. Extraction is optional.
      The studies leave both security questions open.</p>
    <h2>Apple Metal · One BLAKE3 dispatch</h2>
    <p>The <a href="${designPath("METAL.md")}">M7 plan</a> covers nine kernels. The first study
      checks a model of <code>chain</code>, which hashes leaves and pairs of child digests.
      Given the right buffers, sizes and key state, the
      <a href="${designPath("metal/declarations.txt")}">Lean statements</a> show how the numeric
      arguments extracted from Rust give the reference digest and place it at the right offset.</p>
    <p>The <a href="${designPath("metal/README.md")}#audit-queue">seven review groups</a>
      identify assumptions about the shader and its caller.
      The <a href="${designPath("metal/replay.txt")}">303 row comparisons and 505 command traces</a>
      ran on the CPU. Device execution, command completion, fallback and the other eight kernels
      still need separate proofs.</p>
    <h2>M2 · Official kernel replay</h2>${tagValues(table)}
    <p>The two Lean projects share one decoded predicate. Audit totals include each project’s local declarations. The searchable inventory counts each name once and also includes types, constructors, recursors and generated helpers.</p>
    <p>Past modules remain visible for context. Historical and recursive results are excluded from flat coverage. A declaration count cannot measure security.</p>
    ${independence()}
    <h2>Fixtures and agreement with Rust</h2>${tagValues(data)}
    <p>${link("examples",null,"Inspect all "+format(c.admission[0]+c.raw[0])+" cases","alt-button")} · <a href="examples.tsv" download>Download TSV</a></p>
    <p>The <a href="rosters.tsv" download>combined trial records (TSV)</a> compare the caller’s requirements,
      the disclosed signatures and the admitted roster. ${link("compare","full","Read the outcomes")}.</p>
    <p>The two full fixtures exercise raw witness checking. The compact proof verifier still needs an independent implementation and a correspondence proof.</p>
    <details><summary>Named Rust agreement tests · ${c.agreement.length}</summary>
      <p>Some inherited tests exercise historical or recursive components. They are regression checks only.</p>
      <ul>${c.agreement.map(name => h`<li>${mono(name)}</li>`)}</ul></details>
    <h2>Portable Rust extraction</h2>
    <p>${declLink("RustRoster.prefix_len")} returns the admission offset.
      ${declLink("RustRoster.admit")} returns the roster, hints and remaining proof.
      Both use immutable input slices. The claims cover the returned bytes and rejection.</p>
    ${tagValues([["Extraction target",mono(ex.target.triple)],["Pointer width",ex.target.pointer_width+" bits"],
      ["Rust toolchain",mono(ex.pins.nightly)],["Charon",mono(ex.pins.charon)],["Aeneas",mono(ex.pins.aeneas)],
      ["Code generation flags",mono(ex.flags.rustc.join(" "))],["Test compiler",mono(c.pins.rustc)],
      ["Source and tool record",h`<a href="${host}/blob/${report.source}/pq-fat-pointer/verification/rust/extraction.toml">Pinned profile</a>`]])}
    <h2>Reproduce the checks</h2>
    <p>Use a checkout of the <a href="${reviewFolder}">review material</a> with Git history and the <a href="${reviewFolder}/rust#reproduce-on-x86-64-linux">extraction prerequisites</a>. The checked source identifies the proof inputs. The review revision adds the resulting register and documentation. Run these commands from <code>pq-fat-pointer</code>.</p>
    ${codeBlock("Official replay and register check","./engine/setup.sh\ncd verification\n./rust/extract.sh --install\nrun=$(mktemp -d)\n./check.sh --full --work-dir \"$run/replay\"\npython3 -B -m register \"$run/replay\"")}
    <p>Leap accelerates iteration. The final check uses a clean official Lean build, regenerates the Rust model and runs <code>leanchecker --fresh</code> on the combined imports.</p>
    ${reviewRef && h`<h3>Rebuild the original M2 release</h3>
    <p>Use the commit containing the <a href="${host}/blob/c3c4fbdbac238bd60250e15542541b31ed23af4a/pq-fat-pointer/verification/RESULTS.md">release record</a>
      whose review revision matches <code>${reviewRef}</code>. That record is added after the manual and dashboard are built.
      Read it from a trusted checkout. The same extraction prerequisites apply.</p>
    ${codeBlock("From the verification directory","run=$(mktemp -d)\npython3 -B -m dashboard.reproduce \"$run/full\"")}
    <p>The command generates both full signed batches, runs the official checks, inspects all named declarations and
      compares every M2 file with the recorded release. The result is in <code>matched.json</code>.</p>
    <p>For the current interface, follow the <a href="${host}/blob/dev/pq-fat-pointer/verification/dashboard/BROWSER.md">graph build instructions</a>.
      The interface refresh checks the original release and preserves the register, worksheets, manual and Lean terms byte for byte.</p>`}
    <details class="review-changes">
      <summary>Try changing the quorum rule on a temporary copy</summary>
      <p>The ${link("lean","FlatSpec.Admissible.signers_nonempty","nonempty signer theorem")}
        depends on the ${link("lean","FlatSpec.Admissible.mk","admission conditions")}.
        In the <a href="#compare/quorum">quorum example</a>, four stake units out of six fail the test
        <code>12 &lt; 12</code>. Allowing equality changes that outcome, even though the printed type of the
        theorem stays the same.</p>
      <p>After the full reproduction command above, run this optional comparison. It compiles and
        replays both edits with the official Lean kernel in temporary directories.</p>
      ${codeBlock("From the verification directory",'python3 -B -m dashboard.review_changes "$run/full/replay"')}
      <p>Changing just the proof changes its evidence fingerprint. Changing the quorum rule changes
        both meaning and evidence. The command compares one theorem and records no human decision.
        <a href="${reviewFolder}/register#check-a-change-to-the-quorum-rule">Read the experiment</a>.</p>
    </details>
    <details><summary>Source and evidence digests</summary>
      ${tagValues([["Build inputs",mono(c.inputs)],["Preserved declarations",mono(base.digest)],
        ["Current inventory",mono(c.inventory)],["Patched leanVM tree",mono(c.pins.patchedTree)],
        ["Public signing vector",mono(c.signing.fixture)]])}
      ${reviewRef && h`<p><a href="${host}/blob/${reviewRef}/pq-fat-pointer/verification/register/register.json">Compare with the Git record</a></p>`}
      <p><a href="register.json" download>Download the full register</a></p>
    </details>
    <h2>Production baseline</h2>
    <p>The earlier Intel benchmark covers the existing v3 flat engine. Register generation checks
    the original files, executable labels, proof digests and medians. The figures below come
    from that benchmark series.</p>
    <p>In a separate <a href="${reviewFolder}/observations">compatibility check</a>,
      the preserved engine reproduced two complete flat proofs byte for byte. Both passed
      verification in separate Rust processes. The check used public test keys and ran
      alongside Lean. It adds no samples to the benchmark series.</p>
    <p><a href="${reviewFolder}/ENGINE.md">Follow the Rust entry points</a> from the CLI to the final
    opening or <a href="engine-dependencies.tsv" download>download the Cargo graph</a>. It lists normal
    and build dependencies. The guide distinguishes those packages from the flat verification path.</p>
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
  disconnectGraph?.();
  disconnectGraph=undefined;
  const [type, part, context] = location.hash.slice(1).split("/");
  const kind = type || "overview";
  const active = {issued:"declarations",question:"questions",scope:"questions",lean:"declarations",examples:"evidence",case:"evidence",compare:"evidence",decision:"questions"}[kind] || kind;
  for (const a of document.querySelectorAll("#sections a")) {
    if (a.hash === "#" + active) a.setAttribute("aria-current","page");
    else a.removeAttribute("aria-current");
  }
  root.setAttribute("aria-busy","true");
  let result, pageTitle, diagram;
  try {
    const key = decodeURIComponent(part || "");
    if (kind==="questions" || kind==="declarations") {
      if (kind==="declarations") await getIndex();
      result=listPage(kind);
      pageTitle=kind==="questions" ? "Review questions" : "Lean declarations";
    } else if (kind==="current") {
      result=currentStatus();
      pageTitle="Verification status";
    } else if (kind==="rules") {
      diagram=dependencyMap(key,context);
      result=diagram.page;
      pageTitle="Dependency graph";
    } else if (kind==="issued") {
      result=issuedGuide(key);
      pageTitle="M3-08 · Forwarded certificates";
    } else if (kind==="decision") {
      await getIndex();
      result=decisionPage();
      pageTitle="Design decisions";
    } else if (kind==="examples") {
      await Promise.all([getIndex(),getExamples()]);
      result=listPage(kind);
      pageTitle="Test cases";
    } else if (kind==="compare") {
      await Promise.all([getIndex(),getExamples()]);
      const pair = pairs.find(p=>p.key===key);
      if (!pair) throw Error("This comparison is absent from the current register.");
      result=comparisonPage(pair);
      pageTitle=pair.title;
    } else if (kind==="case") {
      await Promise.all([getIndex(),getExamples()]);
      const row = caseRow(key);
      result=casePage(row);
      pageTitle=caseGroups[row.scope]+" · "+row.name;
    } else if (kind==="scope") {
      await getIndex();
      const rows = scopeRows(key);
      if (listState.scope.id!==key) listState.scope={q:"",type:"",use:"",module:"",page:0,id:key,rows};
      result=listPage(kind);
      pageTitle=key+" · Review dependencies";
    } else if (kind==="question") {
      result=await question(key);
      pageTitle=key + " · " + report.packets[key].title;
    } else if (kind==="lean") {
      result=await declaration(key,context);
      pageTitle=key;
    } else if (kind==="evidence") {
      await getIndex();
      result=evidence();
      pageTitle="Replay evidence";
    } else if (kind==="overview" || kind==="main") {
      result=overview();
      pageTitle="BLINCS proof verification";
    } else throw Error("This section is absent from the register.");
    if (event!==sequence) return;
    title(pageTitle);
    put(root,result);
    if (["questions","declarations","scope","examples"].includes(kind)) enableList(kind);
    if (kind==="current") enableEvidenceFilter();
    if (kind==="lean") enableImpact(key);
    if (diagram) disconnectGraph=diagram.enable();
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
  [report,progress] = await Promise.all([payload("register"),payload("progress")]);
  if (![progress.revision,progress.study,progress.relay,progress.access,progress.issuance].every(s=>/^[0-9a-f]{40}$/.test(s))
      || !progress.issued?.guide || !progress.issued.printedHash || !progress.issued.cases || !progress.issued.updates || !progress.issued.declarations || !progress.issued.accounting
      || Object.keys(progress.requirements).length!==Object.keys(report.packets).length
      || Object.keys(report.packets).some(k=>!Array.isArray(progress.requirements[k])))
    throw Error("Incomplete dependency record.");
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

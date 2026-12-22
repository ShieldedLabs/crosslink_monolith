"use strict";

// Each view has its own edges. The M3 DAG is a suggested order of review.
// The other DAG is derived from references in the checked M2 declarations.
function dependencyMap(key, mode) {
  const lean = key === "lean" || Object.hasOwn(progress.requirements,key);
  const rec = key==="recursion" || Object.hasOwn(progress.current.recursion,key);
  const rules = rec ? progress.current.recursion : lean ? report.packets : progress.protocol;
  const ids = Object.keys(rules).sort();
  let selected = ["lean","recursion"].includes(key) ? "" : key;
  if (selected && !Object.hasOwn(rules,selected)) throw Error("Unknown dependency graph entry.");
  let direct = !!selected && mode === "direct";
  const parents = id => lean ? progress.requirements[id] : rules[id].parents;
  const children = id => ids.filter(x=>parents(x).includes(id));
  const up = new Map(), levels = [];
  let todo = ids.slice();
  while (todo.length) {
    const row = todo.filter(id=>parents(id).every(p=>up.has(p)));
    if (!row.length) throw Error("Inconsistent dependency order.");
    levels.push(row);
    for (const id of row) up.set(id,new Set(parents(id).flatMap(p=>[p,...up.get(p)])));
    todo = todo.filter(id=>!up.has(id));
  }
  // Group related entries together without changing the order of the layers.
  const positionOf = new Map();
  for (const row of levels) {
    const score = id=>parents(id).reduce((n,p)=>n+positionOf.get(p),0)/Math.max(1,parents(id).length);
    if (lean || row.length===2) row.sort((a,b)=>score(a)-score(b));
    row.forEach((id,i)=>positionOf.set(id,(i+.5)/row.length));
  }
  const reaches = (a,b)=>up.get(b).has(a);
  const label = id=>id+" · "+rules[id].title;
  const view = rec ? "recursion" : lean ? "lean" : "";
  const summary = rec ? "Arrows suggest a review order for full verification of two flat proofs. Choose a requirement to see its scope, available Lean proofs and earlier work. All seven technical audits are pending." : lean
    ? "Each node represents the first Lean declaration in one audit question. Arrows follow actual type, definition and proof dependencies, passing through intermediate helpers."
    : "These nine requirements are agreed. Arrows suggest an order for reviewing them. Pick a requirement to see its evidence and what remains to prove.";
  const tabs = [["","Protocol",Object.keys(progress.protocol).length],["recursion","Recursion",Object.keys(progress.current.recursion).length],["lean","Lean questions",items.length]];
  const page = h`<section class="dependency-page">
    <div class="graph-intro">
      <div><p class="overline">${rec ? "Two-child recursion" : lean ? "Flat proof · M2 register" : "Flat proof · M3 requirements"}</p><h1>Dependency graph</h1></div>
      <nav aria-label="Graph views" class="graph-tabs">
        ${tabs.map(([slug,name,n])=>h`<a href="${route("rules",slug)}" ${slug===view && h`aria-current="page"`}>${name} <b>${n}</b></a>`)}
      </nav>
    </div>
    <p class="graph-summary">${summary}</p>
    <div id="dependency-view" class="${lean ? "lean-map" : "protocol-map"}">
      <div class="graph-column">
        <div class="graph-tools">
          <select aria-label="Choose a graph entry" id="graph-select">
            <option value="">${lean ? "Find a question" : "Choose a requirement"}</option>
            ${ids.map(id=>h`<option value="${id}">${label(id)}</option>`)}
          </select>
          <button type="button" id="direct" aria-pressed="false" disabled>Direct links</button>
          <button type="button" id="graph-reset" disabled>Reset</button>
          <button type="button" id="jump-detail">Details ↓</button>
        </div>
        <div class="graph-viewport" role="region" aria-label="Dependency diagram" tabindex="0"><div id="diagram"></div></div>
        <div class="graph-legend">
          <span class="before">Prerequisites</span><span class="after">Dependents</span>
          ${lean && Object.entries(statuses).map(([k,v])=>h`<span><i class="state-dot ${k}"></i>${v}</span>`)}
        </div>
      </div>
      <aside id="graph-detail" tabindex="-1" aria-live="polite" aria-atomic="true"></aside>
    </div>
    <div class="graph-note">
      <h2>Reading the arrows</h2>
      <p>Read from top to bottom. The full graph omits shortcuts when a longer path connects the same entries. Select an entry and switch on <strong>Direct links</strong> to see all its immediate connections, including those shortcuts.</p>
      ${rec ? h`<p>These are review dependencies. The <a href="${designPath("recursion/REVIEW.md")}">original partial merge</a> has a narrower scope. ${link("current","","Compare the evidence")}.</p>` : lean ? h`<p>Each path stops at the next primary declaration. Secondary roots can add further dependencies.
        Open a question and choose <strong>Trace dependencies</strong> for the complete list. An arrow alone says nothing about whether a proof is complete.</p>`
        : h`<p>Protocol links describe a review sequence. For dependencies extracted from Lean, switch to ${link("rules","lean","the M2 questions")}.
        The <a href="${designPath("protocol/REVIEW.md")}">M3 record</a> tracks the additional work on compact proofs.</p>`}
    </div>
  </section>`;

  function references(rule,field) {
    let text = rule[field];
    const parts = [];
    for (const [name,path] of rule.sources[field]) {
      const i = text.indexOf(name);
      if (i<0) throw Error("The Lean source links differ from the review record.");
      parts.push(text.slice(0,i),h`<a class="graph-source" href="${host}/blob/${progress.revision}/pq-fat-pointer/${path}">${name}</a>`);
      text=text.slice(i+name.length);
    }
    return [...parts,text];
  }

  // Keep the submitted fixture fixed. The alternatives concern the earlier
  // history, except for the explicit test of a negative verifier result.
  const samples = [
    ["exact","Exact honest issuance","The experiment recorded this exact statement and proof before submission."],
    ["import","Only an inbox copy","A public copy alone gives no evidence of who produced it."],
    ["private","Private call only","The same bytes can be made privately. This experiment has no independent record of that issuance."],
    ["future","Issued later","The experiment must fix its history before this submission."],
    ["failed","Failed generation","A request that produced no certificate cannot excuse a copy."],
    ["proof-last","Different proof","The statement matches, but a single changed proof byte breaks the match."],
    ["vote","Different vote","The vote belongs to the exact statement that was signed."],
    ["bitmap","Different bitmap","The bitmap fixes which signatures the proof covers."],
    ["seats","Different roster size","The roster length belongs to the public statement."],
    ["root","Different roster root","The statement commits to a particular ordered roster."],
    ["profile","Different profile","The system and complete caller configuration must match."],
    ["split-across-records","Two partial matches","The two byte strings must match together in a single earlier record."],
    ["rejected-exact","Forced rejection","This test supplies a rejection. Even an exact earlier issuance cannot override it."],
  ];

  function replayExample() {
    return h`<div class="duty-test">
      <h3>When Bob forwards Alice’s proof</h3>
      <p>Assume the verifier accepted Bob’s proof. Vary the earlier record, or try a rejection in the last test.</p>
      <label for="duty-case">What does the experiment know?</label>
      <select id="duty-case">${samples.map(([id,name])=>h`<option value="${id}">${name}</option>`)}</select>
      <output for="duty-case" aria-live="polite" aria-atomic="true"></output>
      <p class="duty-source"><a href="${designPath("protocol/issued-only/cases.tsv")}">${progress.issued.total} Lean and Rust test cases</a></p>
    </div>`;
  }

  function enableReplay(detail) {
    const select=detail.querySelector("#duty-case");
    if (!select) return;
    const output=detail.querySelector(".duty-test output");
    const labels={prior:"No new extraction",extract:"Full extraction required",reject:"Certificate rejected"};
    function update() {
      const [key,,explanation]=samples[select.selectedIndex];
      const answer=progress.issued.cases[key];
      if (!Object.hasOwn(labels,answer)) throw Error("Missing M3-08 test result.");
      output.dataset.duty=answer;
      put(output,h`<strong>${labels[answer]}</strong> ${explanation}`);
    }
    select.addEventListener("change",update);
    update();
  }

  function copyModel() {
    return h`<details class="copy-model">
      <summary>Can the two rules require the same guarantee?</summary>
      <p>Bob may forward Alice’s recorded proof without a new opening. Now consider the same
        program receiving those bytes before it starts, with no evidence of their origin.
        The security claim must cover every permitted input to that program.</p>
      <fieldset><legend>Try assumptions about the experiment</legend>
        <label><input type="checkbox" id="copy-covered" checked>
          For every input, the same program can also receive a version with no credited history.</label>
        <label><input type="checkbox" id="copy-affordable" checked>
          That version fits the adversary’s budget.</label>
        <label><input type="checkbox" id="copy-joint" checked>
          Every extractor gives the same distribution of public outputs and openings together
          on the two inputs.</label>
      </fieldset>
      <output for="copy-covered copy-affordable copy-joint" aria-live="polite" aria-atomic="true"></output>
      <p>These are hypothetical conditions. The result constructs no extractor and assumes no ability to
        copy quantum states. ${link("issued","SEC-04","Check the Lean conditions")} ·
        ${link("issued","SEC-03","Inspect the costs")}</p>
    </details>`;
  }

  function enableCopyModel(detail) {
    const panel=detail.querySelector(".copy-model");
    if (!panel) return;
    const out=panel.querySelector("output");
    function update() {
      const [covered,affordable,joint]=[...panel.querySelectorAll("input")].map(x=>x.checked);
      const missing=!covered ? "A program restricted to earlier issuances may have no uncredited input to check."
        : !affordable ? "The guarantee only covers inputs within budget. The extra input may be out of scope."
        : !joint ? "The same public bytes can have different openings if the extractor has different access."
        : "";
      out.dataset.result=missing ? "open" : "equivalent";
      put(out,missing
        ? h`<strong>The theorem gives no conclusion.</strong> ${missing}`
        : h`<strong>Both rules require the same overall guarantee.</strong>
            One extractor must work across inputs. Its failure bound on the uncredited input
            also covers the original one. The exemption on the recorded submission still applies.`);
    }
    panel.addEventListener("change",update);
    update();
  }

  function coverageExample() {
    const {a,b,overlap,union} = progress.coverage;
    return h`<details class="issuance-test">
      <summary>Can two earlier requests cover all ${format(union)} signers?</summary>
      <p>For a new proof, an extractor may have access to earlier signed batches. Here the vote and ordered roster match exactly.
        A and B share ${format(overlap)} signers. The target selects everyone.</p>
      <fieldset>
        <legend>Which signed inputs did the experiment see?</legend>
        <div class="receipt-options">
          <label><input type="checkbox" id="receipt-a" checked> A · ${format(a)} signers</label>
          <label><input type="checkbox" id="receipt-b" checked> B · ${format(b)} signers</label>
        </div>
        <div class="signer-strip" aria-hidden="true"></div>
        <output for="receipt-a receipt-b" aria-live="polite" aria-atomic="true"></output>
      </fieldset>
      <p>Each block represents ${format(union-a)} signers in roster order. A lacks the first block.
        B lacks the last. Repeating a request adds no new signers.</p>
      <p>With both inputs, Lean and Rust rebuilt the same signed batch and checked it against the target.
        Changing one stake or using another vote kept those signatures out of the result.</p>
      <p><a href="${issuancePath()}">Read the proving request study</a></p>
    </details>`;
  }

  function enableCoverage(detail) {
    const controls = detail.querySelector(".issuance-test fieldset");
    if (!controls) return;
    const {a,b,overlap,union} = progress.coverage;
    const block = union-a;
    const strip = controls.querySelector(".signer-strip"), result = controls.querySelector("output");
    function update() {
      const left = controls.querySelector("#receipt-a").checked;
      const right = controls.querySelector("#receipt-b").checked;
      const covered = (left ? a : 0) + (right ? b : 0) - (left && right ? overlap : 0);
      // A omits the first eighth of the roster and B omits the last.
      const blocks = Array.from({length:union/block},(_,i) =>
        (left && i>0) || (right && i+1<union/block));
      put(strip, h`${blocks.map(present=>h`<span class="${present?"present":"absent"}">${present?"✓":"–"}</span>`)}`);
      const note = left && right ? "Every selected key has a signature."
        : left ? "The first "+format(block)+" signers are missing."
        : right ? "The last "+format(block)+" signers are missing."
        : "This recorder has only the public proof and statement.";
      put(result,h`<strong>${format(covered)} of ${format(union)} covered</strong> ${note}`);
    }
    controls.addEventListener("change",update);
    update();
  }

  function inspector() {
    if (!selected) {
      if (rec) return h`<p class="overline">Full 2-to-1 recursion</p>
        <h2>What must the parent prove?</h2>
        <p>Verify each flat proof in full. Keep the two votes in order and require each quorum independently.</p>
        <div class="gate-list">
          <a href="#rules/REC-02"><b>REC-02 · Scope</b><span>Two flat proofs, one parent</span></a>
          <a href="#rules/REC-06"><b>REC-06 · Who sees the rosters?</b><span>Each flat proof supplies its own roster to the circuit.</span></a>
          <a href="#rules/REC-09"><b>REC-09 · Child verification</b><span>Every child check belongs inside the parent.</span></a>
        </div>
        <p>${link("current","","See current evidence")} · <a href="${designPath("compact/v5/FullPair.lean")}">Lean specification</a></p>`;
      if (lean) {
        const n = ids.reduce((s,id)=>s+parents(id).length,0);
        return h`<p class="overline">M2 · Checked register</p>
          <h2>${ids.length} questions, ${n} links</h2>
          <p>Choose a question to trace its prerequisites and see what depends on it. For example, follow
            ${link("rules","SEC-01","honest generation")} or ${link("rules","IMP-04","verifier agreement")}.</p>
          <div class="graph-pills">${Object.entries(statuses).map(([k,v])=>chip(k,report.summary.formal[k]+" "+v.toLowerCase()))}</div>
          <p>All ${progress.agreed.length} design decisions are agreed. ${report.summary.human.pending} declaration audits remain pending.</p>`;
      }
      return h`<p class="overline">M3 · Design record</p>
        <h2>All ${ids.length} requirements agreed</h2>
        <p>On 21 December 2026 the project owner agreed what the compact proof must establish. Each requirement still has open proof work and a pending declaration audit.</p>
        <h3>Two questions before implementation</h3>
        <div class="gate-list">
          <a href="#rules/M3-07"><b>M3-07 · Completeness</b><span>Can the honest prover always produce a certificate?</span></a>
          <a href="#rules/M3-08"><b>M3-08 · Honest attribution</b><span>What must a forwarded certificate establish?</span></a>
        </div>
        <p><a href="${studyPath()}">Feasibility study</a> · <a href="${relayPath()}">Relay study</a> ·
          <a href="${accessPath()}">Verifier replay</a> · <a href="${issuancePath()}">Proving requests</a> · <a href="${issuedPath()}">Earlier extraction study</a></p>
        <p class="muted">The flat protocol awaits adoption. ${link("rules","recursion","Recursion has a separate graph")}.</p>`;
    }
    const id = selected, r = rules[id];
    const row = (title,links)=>h`<div class="link-row"><b>${title}</b><div>
      ${links.length ? links.map(x=>h`<a class="node-link" href="${route("rules",x)}" data-jump="${x}" title="${label(x)}">${x}</a>`) : "None"}</div></div>`;
    if (rec) return h`<div class="inspection" data-selection="${id}">
      <p class="overline">${id}</p><h2>${r.title}</h2>
      <div class="graph-pills">${chip("agreed","Requirement agreed")}${chip("open","Full proof open")}</div>
      <p class="rule-decision">${r.decision}</p>
      <p><a href="${designPath("compact/v5/FULL.md")}">Full 2-to-1 target</a> · ${link("current","","Evidence")}</p>
      ${r.models?.map(m=>h`<h3>Full parent model</h3>
        <p>${m.question}</p>
        <p><a href="${designPath("recursion/full/declarations.txt")+"#"+m.anchor}">Checked statements</a> · <a href="${designPath("recursion/full/REVIEW.md")}">Scope and assumptions</a></p>
        <p class="muted">The Lean model covers this step. Correspondence with the production code and human review remain open.</p>`)}
      <h3>Partial merge baseline</h3>
      <p>The <a href="${designPath("recursion/declarations.txt")+"#"+r.anchor}">original Lean statements</a> cover a partial WHIR merge. Its recipient replays child checks. The full proof must enforce those checks internally.</p>
      <p><a href="${designPath("recursion/REVIEW.md")}">Review notes</a> · ${id >= "REC-08" ? "Declaration audit pending" : "Design decision only"}</p>
      <div class="graph-links">${row("Prerequisites",parents(id))}${row("Dependents",children(id))}</div>
    </div>`;
    const related = Object.keys(progress.protocol).filter(k=>progress.protocol[k].related.includes(id));
    return h`<div class="inspection" data-selection="${id}">
      <p class="overline">${id}</p><h2>${r.title}</h2>
      <div class="graph-pills">${lean ? [state(r),progress.notes[id] && chip("agreed","Design agreed"),
          chip(r.human,"Audit · "+states[r.human])] :
        [chip("agreed","Agreed"),chip("open","Proof work open"),chip("pending","Audit pending")]}</div>
      ${lean ? h`<p>${progress.notes[id] || r.question}</p>
        ${issuedNote(id)}
        <p>Primary declaration · ${declLink(r.roots[0])}</p>
        <p>${link("question",id,"Open "+id,"button")} ${link("scope",id,"Trace dependencies","alt-button")}</p>
        ${related.length>0 && h`<p>Related requirements · ${joinWords(related.map(x=>link("rules",x)))}</p>`}` :
        h`<p class="rule-decision">${r.decision}</p>
        ${id==="M3-08" && h`<h3>Optional proof technique · Historical study</h3>${replayExample()}
          <p>Bob and the verifier need no signatures or issuance log. In the security argument,
            an extractor could help prove honest attribution. The demonstration shows the earlier
            extraction rule. The current requirement allows other proof techniques.</p>`}
        <h3>Evidence</h3><p>${references(r,"evidence")}</p>
        ${id==="M3-07" && h`<p>Keep 17-bit grinding. Lean identifies when the search fails.
          The direct sampling prototype is deferred. <a href="${studyPath()}">Feasibility study</a></p>`}
        ${id==="M3-08" && h`<p>${link("issued","M3-08","Read the Lean statements")} · <a href="${issuedPath()}">Assumptions</a></p>
          <p>The experiment must account for roster and signing risks on the original issuance.
            The attribution guarantee must hold for every submitted certificate, even with unknown provenance.</p>
          ${copyModel()}
          ${coverageExample()}
          <details class="view-test"><summary>Would a verifier log help?</summary>
            <p>A log can save computation. Lean proves that one read of the public bytes is enough to
              reproduce every answer a program gets from repeated reads of those bytes and an accurate
              verifier log. The cost of replay and storage still counts.</p>
            <p>Lean and Rust matched 5,526 verifier events across eight proofs using only public files.
              Each full vote had 814 events. These show what the verifier saw. They leave Alice’s
              earlier proving activity unobserved.</p>
            <p><a href="${accessPath()}">Read the verifier replay study</a></p>
          </details>
          <details class="relay-test"><summary>How did we check the signed batch?</summary>
            <p>Lean read the roster from the proposed proof and used separately supplied signatures to reproduce
              the signed batch byte for byte on two full votes. Bob and the verifier need no signatures.</p>
            <p>Lean and Rust also agreed on 152 checks across eight examples, including changed bytes,
              missing records and repeated copies.</p>
            <p><a href="${relayPath()}">Read the relay study and Lean statements</a></p>
          </details>`}
        <h3>Still to prove</h3><p>${references(r,"remaining")}</p>
        <p><a href="${designPath("protocol/REVIEW.md")+"#L"+r.line}">Full decision record ↗</a></p>
        <p>Related questions · ${joinWords(r.related.map(x=>link("question",x)))}</p>`}
      <div class="graph-links">${row("Prerequisites",parents(id))}${row("Dependents",children(id))}</div>
    </div>`;
  }

  function enable() {
    const canvas = document.getElementById("diagram");
    const detail = document.getElementById("graph-detail");
    const select = document.getElementById("graph-select");
    const nearby = document.getElementById("direct");
    const reset = document.getElementById("graph-reset");
    const viewport = canvas.parentNode;
    let nodes, layout;
    function connect() {
      if (!canvas.isConnected) return;
      const links = [];
      for (const [to,node] of nodes) {
        const from = parents(to).filter(p=>nodes.has(p) && (direct
          ? p===selected || to===selected
          : !parents(to).some(q=>q!==p && reaches(p,q))));
        from.sort((a,b)=>nodes.get(a).offsetLeft-nodes.get(b).offsetLeft);
        from.forEach((p,i)=>{
          const start = nodes.get(p);
          const kind = !selected ? "base" : to===selected || reaches(to,selected) ? "before"
            : p===selected || reaches(selected,p) ? "after" : "faint";
          const x = start.offsetLeft+start.offsetWidth/2, y = start.offsetTop+start.offsetHeight;
          const u = node.offsetLeft+node.offsetWidth*(i+1)/(from.length+1), v = node.offsetTop-2;
          let path = "M"+x+" "+y, a=x, b=y;
          // For a skipped row, route through a gap, never through a button.
          for (const row of layout) {
            const top = row[0].offsetTop, bottom = top+row[0].offsetHeight;
            if (top<=y || bottom>=v) continue;
            const target = x+(u-x)*(top-y)/(v-y);
            const gaps = row.map((n,j)=>j ? (n.offsetLeft+row[j-1].offsetLeft+row[j-1].offsetWidth)/2 : n.offsetLeft-6);
            gaps.push(row.at(-1).offsetLeft+row.at(-1).offsetWidth+6);
            const gap = gaps.reduce((best,g)=>Math.abs(target-g)<Math.abs(target-best)?g:best);
            const m=(top+b)/2;
            path+=" C"+a+" "+m+" "+gap+" "+m+" "+gap+" "+top+" V"+bottom;
            a=gap; b=bottom;
          }
          const m=(v+b)/2;
          path+=" C"+a+" "+m+" "+u+" "+m+" "+u+" "+v;
          links.push({kind,path});
        });
      }
      links.sort((a,b)=>Number(b.kind==="faint")-Number(a.kind==="faint"));
      // All geometry is numeric. The h tag escapes text and attributes.
      put(canvas.querySelector(".wires"),h`<svg aria-hidden="true" width="${canvas.offsetWidth}" height="${canvas.offsetHeight}">
        <defs>${["before","after","faint","base"].map(k=>h`<marker id="tip-${k}" class="${k}" viewBox="0 0 8 8"
          markerWidth="6" markerHeight="6" refX="7" refY="4" orient="auto"><path d="M0,0 L8,4 L0,8 Z"/></marker>`)}</defs>
        ${links.map(({path,kind})=>h`<path class="wire ${kind}" d="${path}" marker-end="url(#tip-${kind})"/>`)}
      </svg>`);
    }
    function show(focus=false) {
      const rows = direct ? [parents(selected),[selected],children(selected)].filter(r=>r.length) : levels;
      const cls = id=>!selected || selected===id ? "" : reaches(id,selected) ? "before"
        : reaches(selected,id) ? "after" : "other";
      nearby.disabled=reset.disabled=!selected;
      nearby.setAttribute("aria-pressed",String(direct));
      select.value=selected;
      put(canvas,h`<div class="wires"></div>${rows.map(row=>h`<div class="graph-level" data-size="${row.length}">
        ${row.map(id=>h`<button type="button" class="rule-node ${cls(id)}" data-id="${id}" aria-pressed="${String(selected===id)}"
          aria-label="${label(id)+" · "+(lean?statuses[rules[id].formal]:"Agreed")}" title="${label(id)}">
          ${lean && h`<i class="state-dot ${rules[id].formal}"></i>`}<b>${id}</b>${!lean && h`<span>${rules[id].title}</span>`}
        </button>`)}
      </div>`)}
      `);
      nodes = new Map([...canvas.querySelectorAll(".rule-node")].map(b=>[b.dataset.id,b]));
      layout = rows.map(row=>row.map(id=>nodes.get(id)));
      put(detail,inspector());
      enableReplay(detail);
      enableCopyModel(detail);
      enableCoverage(detail);
      connect();
      const target = nodes.get(selected);
      viewport.scrollLeft = target ? target.offsetLeft+target.offsetWidth/2-viewport.clientWidth/2 : 0;
      if (focus) (target || select).focus({preventScroll:true});
    }
    function choose(id,focus=false) {
      selected=id;
      if (!id) direct=false;
      history.replaceState(null,"",route("rules",id||view)+(direct?"/direct":""));
      show(focus);
    }
    canvas.addEventListener("click",e=>{
      const b=e.target.closest(".rule-node");
      if (b) choose(b.dataset.id===selected ? "" : b.dataset.id,true);
    });
    select.onchange=()=>choose(select.value);
    nearby.onclick=()=>{direct=!direct; choose(selected);};
    reset.onclick=()=>choose("",true);
    detail.addEventListener("click",e=>{
      const link=e.target.closest("[data-jump]");
      if (!link || e.ctrlKey || e.metaKey || e.shiftKey || e.altKey) return;
      e.preventDefault();
      choose(link.dataset.jump,true);
      if (viewport.getBoundingClientRect().bottom<0) viewport.scrollIntoView({block:"center"});
    });
    document.getElementById("jump-detail").onclick=()=>{
      detail.focus({preventScroll:true});
      detail.scrollIntoView({block:"start"});
    };
    show();
    const observer = new ResizeObserver(connect);
    observer.observe(canvas);
    return ()=>observer.disconnect();
  }
  return {page,enable};
}

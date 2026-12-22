// Local, read-only QA for a generated browser and its companion manual.
// Usage: node dashboard/browser-test.cjs PATH_TO_VERIFICATION [SCREENSHOT_DIRECTORY]
// For Firefox set REVIEW_BROWSER=firefox. Executable path overrides are optional.
"use strict";
const assert = require("node:assert/strict");
const fs = require("node:fs");
const http = require("node:http");
const {createHash}=require("node:crypto");
const path = require("node:path");
const {chromium,firefox} = require("playwright-core");
const engine = process.env.REVIEW_BROWSER || "chromium";
if (!["chromium","firefox"].includes(engine)) throw Error("Unknown review browser "+engine);

if (!process.argv[2]) throw Error("Expected a generated verification directory.");
const folder = fs.realpathSync(process.argv[2]);
const snaps = process.argv[3];
const reg = JSON.parse(fs.readFileSync(path.join(folder,"register.json")));
const questions = Object.keys(reg.packets);
const boundariesExpected = JSON.parse(fs.readFileSync(path.join(folder,"names.json"))).separation.entries
  .map(row=>row.name).sort();
for (const must of ["Admission.agree","Blake3Agreement.keyed","Blake3Agreement.derive",
                    "Blake3Agreement.gates","FlatSpec.ValidFatPointer","FlatContract.Caller.read",
                    "RustPilot.execute","Admission.execute_agrees","WotsAgreement.matches_iff",
                    "RustRoster.admit","RosterReference.admit","Admission.admit_typed",
                    "RustPilot.executeParts","Admission.executeParts_agrees","Admission.bad_lengths",
                    "FlatContract.RosterComparison.checkArrays","FlatContract.RosterComparison.fixed_iff",
                    "Admission.compare_rosters"]) {
  assert.ok(boundariesExpected.includes(must), "omitted dependency evidence for "+must);
}
const registerHash=createHash("sha256").update(fs.readFileSync(path.join(folder,"register.json"))).digest("hex");
const sizes = [1380,810,650,390,320];
const mime = {".html":"text/html; charset=utf-8",".css":"text/css",".js":"application/javascript",
              ".json":"application/json",".svg":"image/svg+xml",".tsv":"text/tab-separated-values"};
const server = http.createServer((req,res) => {
  const name = new URL(req.url,"http://localhost").pathname;
  const relative = name.endsWith("/") ? name+"index.html" : name;
  const file = path.resolve(folder,relative.substring("/verification/".length));
  if (!relative.startsWith("/verification/") || !file.startsWith(folder+path.sep)
      || !fs.existsSync(file) || !fs.statSync(file).isFile()) {
    res.writeHead(404); res.end(); return;
  }
  res.setHeader("Content-Type",mime[path.extname(file)] || "text/plain");
  fs.createReadStream(file).pipe(res);
});

(async () => {
  if (snaps) fs.mkdirSync(snaps,{recursive:true});
  await new Promise(ok=>server.listen(0,"127.0.0.1",ok));
  const address = "http://127.0.0.1:"+server.address().port+"/verification/";
  const browser = engine==="firefox"
    ? await firefox.launch({executablePath:process.env.FIREFOX_BIN||undefined})
    : await chromium.launch({executablePath:process.env.CHROMIUM_BIN||undefined,
                             args:["--disable-dev-shm-usage"]});
  try {
    const ctx=await browser.newContext({viewport:{width:1380,height:1000}});
    if (engine==="chromium") await ctx.grantPermissions(["clipboard-read","clipboard-write"]);
    const page=await ctx.newPage();
    const problems=[];
    page.setDefaultTimeout(8500);
    page.on("pageerror",err=>problems.push(String(err)));
    page.on("response",res=>{if (res.status()>=400) problems.push(res.url());});
    page.on("request",req=>{
      if (req.url().startsWith("http") && !req.url().startsWith(address)) problems.push(req.url());
    });
    const size = w => page.setViewportSize({width:w,height:w>=800 ? 1000 : 880});
    async function image(label) {
      if (snaps) await page.screenshot({path:path.join(snaps,label+".png")});
    }
    async function width(label) {
      const result = await page.evaluate(()=>[document.documentElement.scrollWidth,innerWidth]);
      assert.ok(result[0]<=result[1]+1,label+" has horizontal overflow ("+result+")");
    }
    async function show(hash, selector) {
      await page.goto(address+"index.html"+hash);
      await page.locator(selector).first().waitFor({state:"visible"});
      assert.equal(await page.locator("[role=alert]").count(),0,hash);
    }

    async function allQuestions(expected) {
      const seen = [];
      while (true) {
        const links = await page.locator("#results .question").evaluateAll(rows=>
            rows.map(a=>a.hash.split("/").pop()));
        assert.ok(links.length && !links.some(id=>seen.includes(id)), "repeated or empty page");
        seen.push(...links);
        const next = page.locator("#results [data-dir='1']").first();
        if (!await next.count() || !await next.isEnabled()) break;
        await next.click();
      }
      assert.deepEqual(seen.sort(), [...expected].sort());
      const prev = page.locator("#results [data-dir='-1']").first();
      for (let n=0; await prev.count() && await prev.isEnabled(); ++n) {
        assert.ok(n < seen.length, "previous must reach the first page");
        await prev.click();
      }
    }

    const progress = JSON.parse(fs.readFileSync(path.join(folder,"progress.json")));
    const protocol = Object.keys(progress.protocol);
    const lean = progress.requirements;
    const m3 = Object.fromEntries(protocol.map(id=>[id,progress.protocol[id].parents]));
    const rec=Object.fromEntries(Object.entries(progress.current.recursion).map(([k,v])=>[k,v.parents]));
    assert.equal(protocol.length,9);
    assert.equal(Object.keys(rec).length,14);
    await show("#current",".current-status");
    assert.equal(await page.locator(".evidence-levels article").count(),35);
    const levels=page.locator(".evidence-levels");
    for (const key of ["pair","parent","digest","seed","cursor","scalar","root","opening","schedule","sponge","buffer","nonce","physical","geometry","controls","childReplay","orderedClaim","twoPass","pathLink","nonceCheck","initialRead","scalarBatch","sampleBatch","merkleLevel","readComparison","storedPremises","contracts"]) {
      const anchor=progress.current.anchors[key];
      assert.equal(await levels.locator('a[href$="/compact/v5/declarations.txt#'+anchor+'"]').count(),1);
    }
    assert.equal(await levels.locator('a[href$="/compact/storage/declarations.txt#'+progress.current.storageAnchor+'"]').count(),1);
    const seed=levels.locator("article").filter({hasText:"Statement hash"});
    assert.match(await seed.innerText(),/rejection above 1 MiB/);
    assert.equal(await seed.locator('a[href$="/compact/v5/declarations.txt#'+progress.current.anchors.seed+'"]').count(),1);
    const requests=levels.locator('article').filter({hasText:"Six verifier paths"});
    assert.ok((await requests.innerText()).includes(progress.current.cases+" identical requests"));
    assert.equal(await requests.locator('a[href$="/compact/v5/replay.txt"]').count(),1);
    const checkFilter=page.locator("#check-filter");
    const scopeFilter=checkFilter.locator("select");
    const checkQuery=checkFilter.locator('input[type="search"]');
    const visibleEvidence=levels.locator("article:visible");
    await scopeFilter.selectOption({label:"Tests"});
    assert.equal(await visibleEvidence.count(),3);
    await checkQuery.fill("SIBLING   logs");
    assert.equal(await visibleEvidence.count(),1);
    assert.equal(await visibleEvidence.locator('a[href$="/compact/v5/cases/storage.sha256"]').count(),1);
    await checkQuery.fill("unmatched-evidence-name");
    assert.equal(await visibleEvidence.count(),0);
    assert.match(await page.locator("#check-total").innerText(),/No matching evidence/);
    await checkFilter.locator("button").click();
    assert.equal(await visibleEvidence.count(),35);
    await scopeFilter.selectOption({label:"Open proofs"});
    assert.equal(await visibleEvidence.count(),2);
    await checkFilter.locator("button").click();
    assert.equal(await checkQuery.inputValue(),"");
    assert.match(await page.locator(".status-callout").innerText(),/Full recursion runs on CPU/);
    assert.equal(await page.locator('.evidence-levels a[href$="/recursion/full/parents.sha256"]').count(),1);
    assert.equal(await page.locator(".current-list:first-of-type article").count(),28);
    assert.equal(await page.locator("#metal-review article").count(),7);
    await page.click("#metal-review summary");
    for (const [id,r] of Object.entries(progress.current.metal)) {
      const row=page.locator("#metal-review article").filter({hasText:id});
      assert.ok((await row.textContent()).includes(r.question));
      assert.ok((await row.locator("a").last().getAttribute("href")).endsWith("#"+r.anchor));
    }
    await width("status");
    assert.deepEqual(Object.keys(lean).sort(),questions.slice().sort());
    assert.equal(Object.values(lean).flat().length,266);
    // Test the full and immediate-neighbour forms for every node. Compare
    // with the exported adjacency lists, independently of the browser view.
    for (const [view,table] of [["#rules",m3],["#rules/lean",lean],["#rules/recursion",rec]]) {
      await show(view,"#graph-select");
      const node = id=>page.locator('.rule-node[data-id="'+id+'"]');
      const visibleIds=()=>page.locator(".rule-node").evaluateAll(bs=>bs.map(b=>b.dataset.id).sort());
      const reset=page.locator("#graph-reset"),direct=page.locator("#direct");
      const ids=Object.keys(table).sort();
      assert.deepEqual(await visibleIds(),ids);
      assert.equal(await direct.isDisabled(),true);
      assert.equal(await page.locator(".wire").count(),view==="#rules"?9:view==="#rules/recursion"?17:91);
      await node(ids[0]).click();
      assert.equal(await node(ids[0]).getAttribute("aria-pressed"),"true");
      assert.ok(page.url().endsWith("#rules/"+ids[0]));
      await node(ids[0]).click();
      assert.equal(await reset.isDisabled(),true);
      for (const id of ids) {
        await page.selectOption("#graph-select",id);
        const neighbours=[...table[id],...ids.filter(x=>table[x].includes(id))].sort();
        assert.equal(await page.locator(".inspection").getAttribute("data-selection"),id);
        const connected=await page.locator(".node-link").evaluateAll(bs=>bs.map(b=>b.dataset.jump).sort());
        assert.deepEqual(connected,neighbours);
        if (view==="#rules") {
          const entry=progress.protocol[id];
          const text=await page.textContent(".inspection");
          const anchors=await page.locator(".inspection .graph-source").evaluateAll(links=>links.map(a=>a.href));
          assert.deepEqual(anchors,Object.values(entry.sources).flat().map(([,file])=>
              "https://github.com/ShieldedLabs/crosslink_monolith/blob/"+progress.revision+"/pq-fat-pointer/"+file));
          for (const value of [entry.decision,entry.evidence,entry.remaining,"Agreed","Audit pending"])
            assert.ok(text.includes(value),"missing "+id+" review evidence");
          assert.ok((await page.locator('.inspection a[href*="protocol/REVIEW.md"]').getAttribute("href"))
              .endsWith("REVIEW.md#L"+entry.line));
          if (id==="M3-07") {
            assert.ok(text.includes("Keep 17-bit grinding"));
            assert.ok(text.includes("prototype is deferred"));
          }
          if (id==="M3-08") {
            for (const phrase of ["Extraction is optional","no signatures or issuance log","every submitted certificate"])
              assert.ok(text.includes(phrase));
            assert.equal(await page.locator('.inspection a[href$="protocol/relay"]').getAttribute("href"),
              "https://github.com/ShieldedLabs/crosslink_monolith/tree/"+progress.relay+"/pq-fat-pointer/verification/protocol/relay");
            const demo=page.locator(".duty-test");
            const sample=demo.locator("#duty-case");
            const answer=demo.locator("output");
            assert.equal(await sample.inputValue(),"exact");
            assert.equal(await answer.getAttribute("data-duty"),"prior");
            assert.equal(await answer.getAttribute("aria-live"),"polite");
            assert.equal(await demo.locator("a").getAttribute("href"),
              "https://github.com/ShieldedLabs/crosslink_monolith/blob/"+progress.revision+
              "/pq-fat-pointer/verification/protocol/issued-only/cases.tsv");
            const choices=["exact","import","private","future","failed","proof-last","vote","bitmap",
                           "seats","root","profile","split-across-records","rejected-exact"];
            assert.deepEqual(await sample.locator("option").evaluateAll(xs=>xs.map(x=>x.value)),choices);
            const labels={prior:"No new extraction",extract:"Full extraction required",reject:"Certificate rejected"};
            for (const key of choices) {
              await sample.selectOption(key);
              const duty=key==="exact"?"prior":key==="rejected-exact"?"reject":"extract";
              assert.equal(progress.issued.cases[key],duty);
              assert.equal(await answer.getAttribute("data-duty"),duty);
              assert.equal(await answer.locator("strong").textContent(),labels[duty]);
              await width("M3-08 "+key);
            }
            await sample.selectOption("exact");
            const model=page.locator(".copy-model");
            await model.locator("summary").click();
            const controls=model.locator('input[type="checkbox"]');
            const conclusion=model.locator("output");
            assert.equal(await controls.count(),3);
            assert.equal(await conclusion.getAttribute("data-result"),"equivalent");
            assert.equal(await conclusion.getAttribute("aria-live"),"polite");
            for (let mask=0; mask<8; mask++) {
              for (let j=0; j<3; j++) await controls.nth(j).setChecked(!!(mask&(1<<j)));
              assert.equal(await conclusion.getAttribute("data-result"),mask===7?"equivalent":"open");
              assert.match(await conclusion.innerText(),!(mask&1)?/no uncredited input/:
                !(mask&2)?/out of scope/:!(mask&4)?/different access/:/One extractor/);
              assert.equal(await sample.inputValue(),"exact");
              assert.equal(await answer.getAttribute("data-duty"),"prior");
              await width("M3-08 conditions "+mask);
            }
            assert.equal(await model.locator('a[href="#issued/SEC-04"]').count(),1);
            assert.equal(await model.locator('a[href="#issued/SEC-03"]').count(),1);
            await model.locator("summary").click();
            const exampleInputs=page.locator(".issuance-test");
            await exampleInputs.locator("summary").click();
            const sourceA=exampleInputs.locator("#receipt-a");
            const sourceB=exampleInputs.locator("#receipt-b");
            const checkCoverage=async (count,pattern,n)=>{
              assert.equal(await exampleInputs.locator(".signer-strip span").count(),8);
              assert.equal(await exampleInputs.locator("output strong").textContent(),count+" of 1,024 covered");
              assert.match(await exampleInputs.locator("output").textContent(),pattern);
              assert.equal(await exampleInputs.locator(".present").count(),n);
              await width("M3-08 "+count);
            };
            await checkCoverage("1,024",/Every selected key/,8);
            await sourceB.uncheck();
            await checkCoverage("896",/first 128/,7);
            assert.ok(await exampleInputs.locator(".signer-strip span:first-child.absent").isVisible());
            await sourceA.uncheck();
            await checkCoverage("0",/only the public proof and statement/,0);
            await sourceB.focus();
            await page.keyboard.press("Space");
            await checkCoverage("896",/last 128/,7);
            assert.ok(await exampleInputs.locator(".signer-strip span:last-child.absent").isVisible());
            await sourceA.check();
            await checkCoverage("1,024",/Every selected key/,8);
            assert.equal(await exampleInputs.locator("a").getAttribute("href"),
              "https://github.com/ShieldedLabs/crosslink_monolith/tree/"+progress.issuance+"/pq-fat-pointer/verification/protocol/issuance");
            assert.match(await exampleInputs.innerText(),/share 768 signers/);
            assert.match(await exampleInputs.innerText(),/one stake or using another vote/);
            await exampleInputs.locator("summary").click();
            const replay=page.locator(".view-test");
            await replay.locator("summary").click();
            const replayText=await replay.innerText();
            for (const phrase of ["one read of the public bytes","cost of replay and storage","5,526 verifier events",
                "only public files","814 events"]) assert.ok(replayText.includes(phrase),phrase);
            assert.equal(await replay.locator("a").getAttribute("href"),
              "https://github.com/ShieldedLabs/crosslink_monolith/tree/"+progress.access+"/pq-fat-pointer/verification/protocol/public-access");
            await width("M3-08 replay");
            await replay.locator("summary").click();
            const example=page.locator(".relay-test");
            await example.locator("summary").click();
            assert.match(await example.innerText(),/separately supplied signatures/);
            assert.match(await example.innerText(),/152 checks across eight examples/);
            await example.locator("summary").click();
          }
        } else if (view==="#rules/recursion") {
          const entry=progress.current.recursion[id];
          const detail=page.locator(".inspection");
          assert.ok((await detail.textContent()).includes(entry.decision));
          assert.equal(await detail.locator('a[href$="/recursion/declarations.txt#'+entry.anchor+'"]').count(),1);
          for (const model of entry.models || []) {
            assert.ok((await detail.textContent()).includes(model.question));
            assert.equal(await detail.locator('a[href$="/recursion/full/declarations.txt#'+model.anchor+'"]').count(),1);
          }
          assert.ok((await detail.textContent()).includes("Full proof open"));
        } else {
          const q=reg.packets[id];
          assert.equal(await page.locator(".inspection code").textContent(),q.roots[0]);
          assert.equal(await page.locator(".inspection .issued-note").count(),progress.issued.updates[id]?1:0);
          assert.equal(await page.locator(".inspection .button").getAttribute("href"),"#question/"+id);
          assert.equal(await page.locator(".inspection .badge.agreed").count(),progress.notes[id]?1:0);
          assert.equal(await page.locator(".inspection .badge."+q.formal).count(),1);
          assert.equal(await page.locator(".inspection .badge."+q.human).count(),1);
        }
        if (await direct.getAttribute("aria-pressed")==="false") await direct.click();
        assert.deepEqual(await visibleIds(),[...neighbours,id].sort());
        assert.equal(await page.locator(".wire").count(),neighbours.length);
        assert.ok(page.url().endsWith("#rules/"+id+"/direct"));
        await width(id+" direct");
      }
      await reset.click();
      assert.deepEqual(await visibleIds(),ids);
      assert.equal(await direct.isDisabled(),true);
      assert.ok(page.url().endsWith(view));
    }
    // Every current statement on the site must be the exact stock Lean output.
    await show("#rules/M3-08",".inspection");
    await page.locator('.inspection a[href="#issued/M3-08"]').click();
    const printedNames=new Set();
    for (const [key,group] of Object.entries(progress.issued.guide)) {
      if (key!=="M3-08") await page.locator('.reading-groups a[href="#issued/'+key+'"]').click();
      const panel=page.locator('.issued-guide[data-group="'+key+'"]');
      await panel.waitFor();
      assert.equal(await panel.locator(".reading-groups [aria-current]").count(),1);
      assert.equal(await panel.locator(".printed-digest").textContent(),progress.issued.printedHash);
      assert.equal(await panel.locator(".issued-topic h2").textContent(),group.question);
      assert.equal(await panel.locator(".badge.pending").count(),1);
      const values=await panel.locator(".printed").evaluateAll(rows=>rows.map(r=>({
        name:r.querySelector("summary code").textContent,text:r.querySelector("pre code").textContent,
        hash:r.querySelector("a").hash,open:r.open
      })));
      assert.deepEqual(values,group.items.map(({name,text,line},i)=>
        ({name,text,hash:"#L"+line+"-L"+(line+text.split("\n").length-1),open:i===0})));
      for (const item of group.items) {
        assert.ok(!printedNames.has(item.name));
        printedNames.add(item.name);
      }
      await panel.locator(".printed summary").last().click();
      await width("M3-08 statements "+key);
    }
    assert.equal(printedNames.size,84);
    await page.locator('.issued-guide a[href="#declarations"]').click();
    await page.locator('.page-heading a[href="#issued/M3-08"]').click();
    await page.locator('.issued-guide[data-group="M3-08"]').waitFor();
    await show("#rules/M3-07/direct",".inspection");
    await page.locator('[data-jump="M3-06"]').click();
    assert.ok(page.url().endsWith("#rules/M3-06/direct"));
    await page.locator("#direct").click();
    assert.equal(await page.locator(".rule-node").count(),9);
    await page.locator('.inspection a[href="#question/SEC-03"]').click();
    await page.locator(".agreed-scope").waitFor();
    await page.locator(".scope-link .alt-button").click();
    await page.locator('.inspection[data-selection="SEC-03"]').waitFor();
    assert.equal(await page.locator(".rule-node").count(),58);
    await show("#overview",".map");
    assert.equal(await page.locator(".question").count(),reg.summary.formal.open);
    assert.equal(await page.locator(".review-summary a").count(),3);
    assert.equal(await page.locator(".question .badge.agreed").count(),reg.summary.formal.open);
    await page.locator(".actions .button").click();
    await page.waitForSelector(".current-status");
    await show("#overview",".map");
    await page.locator('.review-summary a[href="#decision"]').click();
    await page.waitForSelector(".decisions");
    assert.equal(await page.locator(".decisions .badge.agreed").count(),8);
    assert.equal(await page.locator('.decisions a[href="#rules/M3-08"]').count(),1);
    assert.equal(await page.locator('.decisions a[href$="protocol/issued-only"]').count(),1);
    const links=await page.locator(".decisions li>div a").evaluateAll(rows=>rows.map(a=>a.hash.split("/").pop()));
    const agenda = JSON.parse(fs.readFileSync(path.join(folder,"names.json"))).decisions;
    assert.deepEqual(links,agenda.flatMap(d=>d.codes.concat(d.support)));
    assert.deepEqual([...links].sort(),[...questions].sort());
    const primary=await page.locator(".decisions li>div>a").evaluateAll(rows=>rows.map(a=>a.hash.split("/").pop()));
    const files=fs.readdirSync(folder).filter(name=>name.endsWith(".zip"));
    assert.equal(files.length,1);
    const offlineRequest=page.waitForEvent("download");
    await page.click(".brief a.offline");
    assert.deepEqual(fs.readFileSync(await (await offlineRequest).path()),fs.readFileSync(path.join(folder,files[0])));
    for (const key of questions.filter(id=>reg.packets[id].formal==="open")) assert.ok(primary.includes(key));
    await page.locator('.brief .next a[href="#questions"]').click();
    await page.waitForSelector("#filters");
    await allQuestions(questions);
    await page.selectOption("[name=formal]","open");
    await allQuestions(questions.filter(id=>reg.packets[id].formal==="open"));
    await page.fill("[name=q]","QuantumGoal");
    assert.ok(await page.locator('.question[href="#question/SEC-04"]').isVisible());
    await page.click("#clear");
    await allQuestions(questions);
    await page.fill("[name=q]","NoSuchDeclaration123");
    await page.click("[data-reset]");
    await allQuestions(questions);
    await page.fill("[name=q]","IMP-01");
    await page.click('a[href="#question/IMP-01"]');
    await page.waitForSelector(".expression pre");
    assert.ok((await page.textContent(".expression h3")).includes("Admission.agree"));
    const [file] = await Promise.all([page.waitForEvent("download"), page.locator(".worksheet").click()]);
    assert.equal(file.suggestedFilename(),"BLINCS-IMP-01-"+reg.source.slice(0,10)+".txt");
    assert.deepEqual(fs.readFileSync(await file.path()),
      fs.readFileSync(path.join(folder,"worksheets",registerHash,"IMP-01.txt")));
    await file.delete();
    await page.locator("[data-copy]").first().click();
    const expected=await page.locator(".expression pre code").first().textContent();
    if (engine==="chromium") {
      assert.equal(await page.evaluate(()=>navigator.clipboard.readText()),expected);
    } else {
      // Firefox requires a real paste gesture. Exercise the actual clipboard
      // through a temporary local text area without mocking the write operation.
      await page.waitForFunction(()=>document.querySelector("[data-copy]").textContent==="Copied");
      await page.evaluate(()=>{
        const field=document.createElement("textarea");
        field.id="paste-target"; document.body.append(field); field.focus();
      });
      await page.keyboard.press(process.platform==="darwin"?"Meta+V":"Control+V");
      await page.waitForFunction(()=>document.getElementById("paste-target").value.length>0);
      assert.equal(await page.inputValue("#paste-target"),expected);
      await page.evaluate(()=>document.getElementById("paste-target").remove());
    }
    await page.locator(".expression h3 a").click();
    await page.waitForSelector(".declaration-name");
    assert.equal(await page.textContent(".declaration-name"),"Admission.agree");
    await page.locator("details").last().locator("summary").click();
    const term=await page.locator(".canonical pre").textContent();
    assert.equal(JSON.parse(term)[1],"theorem");
    assert.ok((await page.textContent("main")).includes("matched the exported record"));
    await page.click('#sections a[href="#declarations"]');
    await page.waitForSelector(".declaration-rows");
    const first=await page.locator(".declaration code").first().textContent();
    await page.locator("button[data-dir='1']").first().click();
    assert.notEqual(first,await page.locator(".declaration code").first().textContent());
    await page.fill("[name=q]","FlatSpec.ValidFatPointer");
    await page.selectOption("[name=type]","inductive");
    assert.equal(await page.textContent(".declaration code"),"FlatSpec.ValidFatPointer");
    await page.locator(".declaration").first().click();
    await page.waitForSelector("h1.declaration-name");
    assert.equal(await page.textContent("h1.declaration-name"),"FlatSpec.ValidFatPointer");
    await page.locator(".expression a", {hasText:"FlatSpec.ValidFatPointer.mk"}).click();
    await page.waitForFunction(()=>document.querySelector(".declaration-name")?.textContent==="FlatSpec.ValidFatPointer.mk");
    await show("#declarations","#clear");
    await page.click("#clear");
    await page.selectOption("[name=use]","historical");
    assert.ok((await page.textContent("#matches")).includes(String(reg.summary.coverage.historical)));
    await page.click("#clear");

    // Test actual browser parsing and statement SHA-256 for every local
    // declaration, including numerals beyond JavaScript's safe integer range.
    const [checked,presented]=await page.evaluate(async()=>{
      const roots=new Set(items.flatMap(([,p])=>p.roots));
      const preview=document.createElement("div");
      let shown=0;
      for (const [name] of names) {
        const row=await lookup(name);
        if (!row.checked) throw Error("No browser check for "+name);
        if (!roots.has(name)) continue;
        // Inspect the same DOM fragment used on the question and declaration
        // pages, including secondary statements a reviewer may expand.
        put(preview,await statement(row));
        const link=preview.querySelector("h3 a");
        if (!link || link.textContent!==name || decodeURIComponent(link.hash)!=="#lean/"+name)
          throw Error("Changed declaration link for "+name);
        const src=preview.querySelector(".kind-line a");
        const base="/blob/"+report.source+"/pq-fat-pointer/"+report.modules[row.module].path;
        if (!src || !src.getAttribute("href").endsWith(base+
            (row.line?"#L"+row.line+(row.endLine>row.line?"-L"+row.endLine:""):"")))
          throw Error("Incorrect source link for "+name);
        const args=row.kind==="inductive" ? row.valueDeps.filter(n=>byName.get(n)?.[2]==="ctor"):[];
        const expected=[row.type,...(row.value?[row.value]:[])];
        for (const n of args) expected.push((await lookup(n)).type);
        const code=Array.from(preview.querySelectorAll("pre code"),el=>el.textContent);
        const fields=Array.from(preview.querySelectorAll(".constructor>a"),a=>a.textContent);
        if (JSON.stringify(code)!==JSON.stringify(expected) || JSON.stringify(fields)!==JSON.stringify(args))
          throw Error("Changed declaration text for "+name);
        shown++;
      }
      return [names.length,shown];
    });
    assert.equal(checked,reg.summary.distinct);
    assert.equal(presented,reg.summary.coverage.review);

    // Every question must show its own primary declaration, assumptions and source.
    for (const [key,claim] of Object.entries(reg.packets)) {
      await page.evaluate(key=>location.hash="question/"+key,key);
      await page.waitForFunction(title=>document.querySelector(".principal h1")?.textContent===title,claim.title);
      assert.equal((await page.textContent(".expression h3")).trim(),claim.roots[0]);
      assert.equal(await page.locator(".definitions dt").count(),claim.trust.length+1);
      assert.ok((await page.locator(".kind-line .source").getAttribute("href")).includes(reg.source));
      const update=progress.issued.updates[key];
      assert.equal(await page.locator(".prior-scope").count(),update?1:0);
      if (update) {
        const [note,source]=update;
        const box=page.locator(".principal .issued-note");
        assert.ok((await box.innerText()).includes(note));
        assert.equal(await box.locator("a").first().getAttribute("href"),
          "https://github.com/ShieldedLabs/crosslink_monolith/blob/"+progress.revision+"/pq-fat-pointer/"+source);
        assert.equal(await box.locator("a").nth(1).getAttribute("href"),"#issued/"+key);
        assert.equal(await box.locator("a").last().getAttribute("href"),"#rules/M3-08");
        const original=page.locator(".prior-scope");
        assert.equal(await original.evaluate(el=>el.open),false);
        await original.locator("summary").click();
        assert.ok((await original.textContent()).includes(claim.limit));
        await original.locator("summary").click();
      }
      const resource = "worksheets/"+registerHash+"/"+key+".txt";
      assert.equal(await page.locator(".worksheet").getAttribute("href"),resource);
      const sheet=await page.evaluate(async relative=>(await fetch(relative)).text(),resource);
      for (const text of [key,claim.question,claim.limit,claim.meaningHash,claim.evidenceHash,reg.source,registerHash,
                          "Recursion excluded",...claim.roots,...claim.trust.map(k=>reg.trust[k])]) {
        assert.ok(sheet.includes(text),"missing "+key+" worksheet detail");
      }
      await width(key);
      await page.locator(".scope-link .button").click();
      await page.waitForFunction(title=>document.querySelector(".scope-heading h1")?.textContent===title,claim.title);
      assert.ok((await page.textContent("#matches")).replaceAll(",","").includes(String(claim.evidenceCount)));
      for (const [group,total] of [["review",claim.roots.length],["meaning",claim.semanticCount-claim.roots.length],
                                  ["evidence",claim.evidenceCount-claim.semanticCount]]) {
        await page.selectOption("[name=use]",group);
        const count=await page.textContent("#matches");
        if (!total) assert.equal(count,"No results");
        else assert.equal(Number(count.replaceAll(",","").split(" ").at(-2)),total,key+" "+group);
      }
      await page.click("#clear");
    }
    // Reach the exact declaration from both a proof edge and a meaning edge.
    const sample = "IMP-01";
    for (const role of ["evidence","meaning","review"]) {
      await show("#scope/"+sample,".scope-heading");
      await page.selectOption("[name=use]",role);
      const first=page.locator(".declaration").first();
      const name=await first.locator("code").textContent();
      await first.click();
      await page.waitForSelector("#review-path .chain");
      assert.equal(await page.inputValue("#impact-choice"),sample);
      const chain=await page.locator(".chain li code").allTextContents();
      assert.equal(chain.at(-1),name);
      assert.ok(reg.packets[sample].roots.includes(chain[0]));
      assert.equal(chain.length===1,role==="review");
      assert.equal((await page.locator(".chain li span").allTextContents()).includes("Proof"),role==="evidence");
      await page.locator("#review-path").scrollIntoViewIfNeeded();
      await width(sample+" "+role);
      if (role==="evidence") await image("path");
      await page.click('#review-path a[href="#scope/'+sample+'"]');
      await page.waitForSelector(".scope-heading");
      assert.equal(await page.inputValue("[name=use]"),role);
    }
    await page.click("#clear");
    await show("#lean/FlatSpec.Statement","#impact-choice");
    const targets=await page.locator("#impact-choice option").evaluateAll(xs=>xs.map(x=>x.value));
    assert.ok(targets.length>1);
    await page.selectOption("#impact-choice",targets.at(-1));
    assert.ok(page.url().endsWith("/"+targets.at(-1)));
    await page.reload();
    await page.waitForSelector("#impact-choice");
    assert.equal(await page.inputValue("#impact-choice"),targets.at(-1));

    const caseBytes=fs.readFileSync(path.join(folder,"examples.tsv"));
    assert.equal(createHash("sha256").update(caseBytes).digest("hex"),reg.checked.examplesDigest);
    const cases=caseBytes.toString().trimEnd().split("\n").slice(1).map(line=>line.split("\t"));
    assert.equal(cases.length,reg.checked.admission[0]+reg.checked.raw[0]);
    const testsByID = new Map(cases.map(row=>[row[0]+"-"+row[1],row]));
    const examplesFromPairs = new Set();
    const pairs=JSON.parse(fs.readFileSync(path.join(folder,"names.json"))).pairs;
    assert.deepEqual(pairs.map(p=>p.key),["full","quorum","last","root","keys","limit"]);
    for (const pair of pairs) {
      const hash="#compare/"+pair.key;
      await show(hash,".pair-grid");
      assert.equal(await page.textContent(".comparison h1"),pair.title);
      assert.equal(await page.locator(".pair-menu [aria-current]").getAttribute("href"),hash);
      const linked = await page.locator(".comparison a.question").evaluateAll(links=>links.map(a=>a.hash));
      assert.deepEqual(linked,pair.questions.map(k=>"#question/"+k));
      const trials=page.locator(".roster-trial");
      const comparisons=pair.key==="full" ? reg.checked.rosters : [];
      assert.equal(await trials.count(),comparisons.length);
      if (comparisons.length) {
        assert.equal(comparisons.length,13);
        const savedTrials=page.waitForEvent("download");
        await page.locator('a[download][href="rosters.tsv"]').click();
        const trialBytes=fs.readFileSync(await (await savedTrials).path());
        assert.deepEqual(trialBytes,fs.readFileSync(path.join(folder,"rosters.tsv")));
        const trialLines=trialBytes.toString().trimEnd().split("\n").slice(1);
        assert.deepEqual(trialLines,comparisons.map(check=>{
          const caller=testsByID.get("vote-"+check.pins);
          const vote=testsByID.get("vote-"+check.vote);
          return [check.name,check.mode,check.pins,check.vote,check.size,check.admitted?"admit":"reject",
            check.matched?"match":"reject",caller[4],vote[4],vote[5],check.proof,check.roster||"-"].join("\t");
        }));
        await page.click(".trial-set>summary");
        for (const check of comparisons) {
          const trial=page.locator('[data-trial="'+check.name+'"]');
          const head=trial.locator("summary");
          assert.deepEqual(await head.locator("b").allTextContents(),
            [check.admitted?"Admitted":"Rejected",check.matched?"Match":"No match"]);
          await head.click();
          const digests=await trial.locator("dd code").allTextContents();
          assert.deepEqual(digests,check.admitted?[check.proof,check.roster]:[check.proof]);
          const links=await trial.locator("dd a").evaluateAll(rows=>rows.map(a=>decodeURIComponent(a.hash)));
          assert.deepEqual(links,[check.pins,check.vote].map(label=>"#case/vote-"+label));
          await width("trial "+check.name);
          await head.click();
        }
        await page.locator(".trial-head").scrollIntoViewIfNeeded();
        await image("comparison");
        await page.click(".trial-set>summary");
      }
      assert.equal(await page.locator(".pair-grid article").count(),2);
      for (let i=0;i<pair.samples.length;i++) {
        const sample=pair.samples[i], key=sample.scope+"-"+sample.name;
        const box=page.locator(".pair-grid article").nth(i);
        const row=testsByID.get(key);
        assert.equal(await box.getAttribute("data-case"),key);
        assert.equal(await box.locator("h2").textContent(),sample.caption);
        const result = row[6]==="reject" ? "Rejected" : row[6]==="accept" ? "Valid vote"
          : "Offset "+Number(row[6]).toLocaleString("en-US");
        assert.equal(await box.locator("strong").textContent(),result);
        assert.equal(await box.locator(".pair-link").getAttribute("href"),"#case/"+encodeURIComponent(key));
        examplesFromPairs.add(key);
      }
    }
    for (const key of [...examplesFromPairs, "admission-quorum (1, 1, 1)/3", "vote-h11 full"]) {
      await show("#case/"+encodeURIComponent(key),".case-view .example[open]");
      const row=testsByID.get(key);
      assert.equal(await page.textContent(".case-view h1"),row[1]);
      const results=await page.locator(".case-view dd").allTextContents();
      assert.deepEqual(results.slice(0,3),row.slice(6,9));
      assert.deepEqual(results.slice(-2),row.slice(4,6));
      assert.equal(await page.locator(".case-view .byte-map").count(),row[12]==="-" ? 0 : 1);
      const should=pairs.filter(pair=>pair.samples.some(sample=>sample.scope+"-"+sample.name===key));
      const actual=await page.locator(".case-view .paired-links a").evaluateAll(links=>links.map(a=>a.hash));
      assert.deepEqual(actual,should.map(pair=>"#compare/"+pair.key));
    }
    await show("#question/IMP-05",".paired-links");
    await page.locator('.paired-links a[href="#compare/full"]').click();
    await page.locator(".pair-link").first().click();
    await page.locator(".case-view .byte-map a").click();
    await page.locator(".evidence-card").waitFor();
    assert.ok(page.url().endsWith("#question/IMP-05"));
    await show("#evidence",".independence");
    assert.match(await page.locator("main").innerText(),/513 in the\s+proving request study/);
    assert.match(await page.locator("main").innerText(),/413 in the\s+issuedOnly study/);
    assert.match(await page.locator("main").innerText(),/224 extraction decisions/);
    assert.match(await page.locator("main").innerText(),/48 resource calculations/);
    assert.match(await page.locator("main").innerText(),/303 row comparisons and 505 command traces/);
    assert.equal(await page.locator('main a[href$="metal/README.md#audit-queue"]').getAttribute("href"),
      "https://github.com/ShieldedLabs/crosslink_monolith/blob/"+progress.revision+
      "/pq-fat-pointer/verification/metal/README.md#audit-queue");
    for (const name of ["METAL.md","metal/declarations.txt","metal/replay.txt","protocol/issued-only/inbox.tsv"]) {
      assert.equal(await page.locator('main a[href$="/'+name+'"]').getAttribute("href"),
        "https://github.com/ShieldedLabs/crosslink_monolith/blob/"+progress.revision+
        "/pq-fat-pointer/verification/"+name);
    }
    assert.equal(await page.locator('main a[href$="protocol/issued-only"]').getAttribute("href"),
      "https://github.com/ShieldedLabs/crosslink_monolith/tree/"+progress.revision+"/pq-fat-pointer/verification/protocol/issued-only");
    assert.equal(await page.locator('main a[href$="protocol/issuance"]').getAttribute("href"),
      "https://github.com/ShieldedLabs/crosslink_monolith/tree/"+progress.issuance+"/pq-fat-pointer/verification/protocol/issuance");
    const changes=page.locator(".review-changes");
    await changes.locator("summary").click();
    assert.equal(await changes.locator("pre code").textContent(),
      'python3 -B -m dashboard.review_changes "$run/full/replay"');
    const affected=await changes.locator("a[href^='#lean/']").evaluateAll(rows=>rows.map(a=>a.hash));
    assert.deepEqual(affected,["#lean/FlatSpec.Admissible.signers_nonempty","#lean/FlatSpec.Admissible.mk"]);
    const stakeRoot=affected[0].slice("#lean/".length);
    assert.ok(reg.packets["APP-03"].roots.includes(stakeRoot));
    assert.ok(await page.evaluate(keys=>keys.every(k=>byName.has(k.slice("#lean/".length))),affected));
    await changes.locator("summary").click();
    const cargo=page.waitForEvent("download");
    await page.locator('a[download][href="engine-dependencies.tsv"]').click();
    assert.deepEqual(fs.readFileSync(await (await cargo).path()),
                     fs.readFileSync(path.join(folder,"engine-dependencies.tsv")));
    await page.click('a[href="#examples"]');
    await page.waitForSelector(".example");
    assert.equal(await page.getAttribute("#sections [aria-current]","href"),"#evidence");
    const visited=[];
    while (true) {
      visited.push(...await page.locator(".example").evaluateAll(nodes=>nodes.map(row=>
        [row.querySelector("span span").textContent,row.querySelector("b").textContent].join(" "))));
      const next=page.locator("#results [data-dir='1']").first();
      if (!await next.isEnabled()) break;
      assert.ok(visited.length<cases.length,"repeated example page");
      await next.click();
    }
    assert.deepEqual(visited.sort(),cases.map(([kind,label])=>
      (kind==="vote" ? "Raw vote " : "Roster admission ")+label).sort());
    await page.selectOption("[name=scope]","vote");
    const rejectedLater = cases.filter(c=>c[0]==="vote" && c[9]==="eligible" && c[6]==="reject").length;
    assert.ok(rejectedLater>0);
    await page.selectOption("[name=trace]","later");
    assert.ok((await page.textContent("#matches")).endsWith(rejectedLater+" cases"));
    await page.selectOption("[name=trace]","screen");
    assert.equal(await page.locator(".example").count(),cases.filter(c=>c[0]==="vote" && c[9]==="reject").length);
    await page.selectOption("[name=scope]","admission");
    await page.selectOption("[name=trace]","direct");
    assert.ok((await page.textContent("#matches")).endsWith("of "+reg.checked.direct[0]+" cases"));
    await page.selectOption("[name=trace]","skipped");
    assert.equal(await page.locator(".example").count(),reg.checked.admission[0]-reg.checked.direct[0]);
    await page.selectOption("[name=scope]","vote");
    await page.selectOption("[name=trace]","yes");
    assert.equal(await page.locator(".example").count(),reg.checked.traced);
    await page.selectOption("[name=result]","offset");
    assert.equal(await page.textContent("#matches"),"No results");
    await page.click("[data-reset]");
    await page.selectOption("[name=result]","offset");
    assert.ok((await page.textContent("#matches")).endsWith("of "+reg.checked.admission[1]+" cases"));
    await page.click("#clear");
    for (const label of ["h10 full","h11 full","signed fixture","bitmap 101","unused bit 1023",
                         "opaque suffix","payload at byte limit"]) {
      const row=cases.find(c=>c[1]===label);
      await page.fill("[name=q]",row[5]);
      const found=page.locator(".example").filter({has:page.getByText(label,{exact:true})});
      await found.locator("summary").click();
      const results=await found.locator("dd").allTextContents();
      assert.deepEqual(results.slice(0,3),row.slice(6,9));
      assert.equal(results[3],row[9]==="eligible" ? "Eligible" : "Rejected");
      assert.equal(results[4],row[0]==="admission" ? (row[10]==="skipped" ? "No direct run" : row[10])
        : (row[11]==="yes" ? "Compared" : "Outside this case"));
      assert.deepEqual(results.slice(-2),row.slice(4,6));
      const widths = await found.locator(".byte-map rect").evaluateAll(nodes=>
        nodes.map(node=>[node.getAttribute("x"),node.getAttribute("width")]));
      const expected = row.slice(12);
      const [roster,hints,body] = expected;
      assert.deepEqual(widths,roster==="-" ? [] : [["0",roster],[roster,hints],[row[6],body]],label);
      if (widths.length) {
        assert.equal(Number(roster)+Number(hints),Number(row[6]));
        assert.equal(Number(row[6])+Number(body),Number(row[3]));
        assert.equal(await found.locator(".byte-map li").count(),3);
        assert.equal(await found.locator(".byte-map a").getAttribute("href"),"#question/IMP-05");
      }
    }
    await page.click("#clear");
    const saved=page.waitForEvent("download");
    await page.locator('a[download][href="examples.tsv"]').click();
    assert.deepEqual(fs.readFileSync(await (await saved).path()),caseBytes);
    for (const n of sizes) {
      await size(n);
      for (const [route,sel,label] of [
        ["#overview",".map","overview"],
        ["#current",".current-status","status"],
        ["#rules/recursion","#diagram","recursion"],
        ["#rules/REC-09",".inspection","full-child"],
        ["#rules",".protocol-map","requirements"],
        ["#rules/M3-07",".inspection","sampling"],
        ["#rules/M3-08",".inspection","relay"],
        ["#issued/SEC-02",".issued-guide","issued"],
        ["#rules/lean",".lean-map","dependency"],
        ["#rules/SEC-02/direct",".inspection","direct"],
        ["#decision",".decisions","decision"],
        ["#questions",".questions","questions"],
        ["#question/SEC-02",".evidence-card","knowledge"],
        ["#scope/APP-04",".scope-heading","scope"],
        ["#lean/FlatContract.AuthorisationGoal.endorsements","h1.declaration-name","theorem"],
        ["#declarations",".declaration-rows","declarations"],
        ["#examples",".example-list","examples"],
        ["#compare/full",".pair-grid","full"],
        ["#compare/quorum",".pair-grid","quorum"],
        ["#compare/last",".pair-grid","last"],
        ["#case/admission-signed%20fixture",".case-view .byte-map","signed"],
        ["#case/vote-sparse%201024%202047%20(1023%2C)",".case-view .example[open]","lastSigner"],
        ["#evidence",".detail .note","evidence"]
      ]) {
        await show(route,sel);
        if (label==="relay") {
          for (const key of ["exact","import","rejected-exact","split-across-records"]) {
            await page.selectOption("#duty-case",key);
            await width("M3-08 "+key+" at "+n);
            if (snaps && key==="import" && (n===1380 || n===390 || n===320))
              await page.locator(".duty-test").screenshot({path:path.join(snaps,"forwarded-"+n+".png")});
          }
          await page.selectOption("#duty-case","exact");
          await page.locator(".issuance-test summary").click();
          await page.locator(".issuance-test output").waitFor();
          await width("M3-08 controls "+n);
          await page.locator("#receipt-a").uncheck();
          await width("M3-08 missing "+n);
          if (snaps && (n===1380 || n===390 || n===320)) {
            await page.locator(".issuance-test").screenshot({path:path.join(snaps,"requests-"+n+".png")});
          }
          const panel=page.locator(".issuance-test");
          for (const [toggle,expected,phrase] of [
            ["b","0",/only the public proof/], ["a","896",/first 128/], ["b","1,024",/Every selected key/]
          ]) {
            await panel.locator("#receipt-"+toggle).click();
            assert.equal(await panel.locator("output strong").textContent(),expected+" of 1,024 covered");
            assert.match(await panel.locator("output").textContent(),phrase);
            await width("M3-08 "+expected+" at "+n);
          }
          await panel.locator("summary").click();
          await page.evaluate(()=>window.scrollTo(0,0));
        }
        if (label==="decision") {
          const supports = page.locator(".decisions details");
          for (const item of await supports.all()) {
            await item.locator("summary").click();
            await item.locator("a").first().waitFor();
            await width("supporting questions "+n);
            await item.locator("summary").click();
          }
          await page.evaluate(()=>window.scrollTo(0,0));
        }
        if (label==="examples") {
          const download = page.locator('.page-heading a[download]');
          assert.equal(await download.evaluate(a=>{
            const span=document.createRange();
            span.selectNodeContents(a);
            return span.getClientRects().length;
          }),1,"Download label must stay on one line at "+n);
          await page.fill("[name=q]","signed fixture");
          const map = page.locator(".example").first();
          await map.locator("summary").click();
          const split = map.locator(".byte-map");
          await split.waitFor();
          await width("example regions "+n);
          await split.evaluate(s=>s.scrollIntoView({block:"center"}));
          if (n===1380 || n===390) await image("regions-"+n);
          await page.fill("[name=q]","sparse 1024");
          const item = page.locator(".example").last();
          await item.locator("summary").click();
          await width("expanded example "+n);
          await page.click("#clear");
          await page.evaluate(()=>window.scrollTo(0,0));
        }
        if (label==="theorem") {
          await page.locator("details").last().locator("summary").click();
          await page.waitForSelector(".canonical pre");
        }
        if (label==="evidence") {
          const boundaries=page.locator(".independence [data-origin]");
          assert.deepEqual(await boundaries.evaluateAll(nodes=>nodes.map(b=>b.dataset.origin).sort()),
                           boundariesExpected);
          for (const box of await boundaries.all()) {
            await box.locator("summary").click();
            const name=await box.getAttribute("data-origin");
            assert.equal(await box.locator("p a").first().textContent(),name);
            await width(name+" "+n);
            await box.locator("summary").click();
          }
        }
        await width(n+" "+label);
        if (n===1380||n===390) await image(label+"-"+n);
      }
      await page.goto(address+"manual/");
      assert.ok((await page.textContent("main")).includes("Recursion excluded"));
      // Chapters also link directly to individual questions. Require the
      // catalogue and worksheets to cover each ID once, plus valid prose links.
      const refs=await page.locator('main a[href*="#question/"]').evaluateAll(as=>
        as.map(a=>[a.hash.slice("#question/".length),a.textContent.trim()]));
      assert.ok(refs.every(([code])=>questions.includes(code)));
      const entries=refs.filter(([,text])=>text==="View this question").map(([code])=>code);
      assert.deepEqual(entries.sort(),[...questions].sort());
      const worksheets=await page.locator('main a[href*="worksheets/'+registerHash+'/"]').evaluateAll(as=>
        as.map(a=>a.pathname.split("/").pop()));
      assert.deepEqual(worksheets.sort(),questions.map(code=>code+".txt").sort());
      await width("manual "+n);
      const over=await page.evaluate(()=>[...document.querySelectorAll("main,.content-wrapper,main section")]
        .filter(el=>el.scrollWidth>el.clientWidth+3).map(el=>el.className || el.tagName));
      assert.deepEqual(over,[],"overflow in manual at "+n);
      if (n===1380||n===390) await image("manual-"+n);
      // The desktop chapter control and the mobile panel must also
      // work from the keyboard. Collapsed links must leave the tab order.
      const toggle=page.getByRole("button",{name:"Table of contents",exact:true});
      const list=page.locator("#toc .split-toc table");
      const chapters=page.locator('#toc input[aria-label="Show chapters"]');
      const isInert=sel=>page.locator(sel).evaluate(el=>el.inert);
      if (n<=700) {
        assert.equal(await isInert("#toc"),true);
        await toggle.focus();
        await page.keyboard.press("Enter");
        assert.equal(await toggle.getAttribute("aria-expanded"),"true");
        assert.equal(await isInert("main"),true);
        await page.keyboard.press("Escape");
        assert.equal(await toggle.getAttribute("aria-expanded"),"false");
        assert.equal(await toggle.evaluate(el=>document.activeElement===el),true);
        await page.keyboard.press("Space");
      }
      assert.equal(await isInert("#toc"),false);
      assert.ok(await chapters.isChecked());
      await chapters.focus();
      await page.keyboard.press("Space");
      assert.equal(await list.isVisible(),false);
      await page.keyboard.press("Space");
      await list.waitFor();
      await list.locator("a").nth(1).click();
      assert.equal(await isInert("main"),false);
      assert.equal(await isInert("#toc"),n<=700);
      assert.equal(await page.evaluate(()=>!!document.querySelector("h2:target")),true);
      if (n<=700) assert.equal(await toggle.getAttribute("aria-expanded"),"false");
      await page.locator("main .section-toc a").first().click();
      assert.ok(await page.evaluate(()=>!!document.getElementById(decodeURIComponent(location.hash.slice(1)))));
      await page.locator('main a[href*="#question/APP-04"]').click();
      await page.waitForFunction(()=>document.querySelector(".principal h1")?.textContent==="What a valid fat pointer means");
    }
    assert.deepEqual(problems,[]);
    // A deliberately mismatched local copy must show a useful diagnostic.
    const stale = await ctx.newPage();
    await stale.route("**/names.json",route=>route.fulfill({status:200,contentType:"application/json",body:"{}"}));
    await stale.goto(address+"#declarations");
    await stale.waitForSelector("[role=alert]");
    assert.ok((await stale.textContent("[role=alert]")).includes("match this release"));
    await stale.close();
    const cachedMap=await ctx.newPage();
    await cachedMap.route("**/progress.json",r=>r.fulfill({status:200,contentType:"application/json",body:"{}"}));
    await cachedMap.goto(address+"#rules");
    await cachedMap.waitForSelector("[role=alert]");
    assert.ok((await cachedMap.textContent("[role=alert]")).includes("match this release"));
    await cachedMap.close();
    const mixed=await ctx.newPage();
    await mixed.route("**/examples.tsv",r=>r.fulfill({status:200,body:"unfinished"}));
    await mixed.goto(address+"#examples");
    await mixed.waitForSelector("[role=alert]");
    assert.ok((await mixed.textContent("[role=alert]")).includes("match this release"));
    await mixed.close();
    console.log(engine+" "+browser.version()+" verified "+questions.length+" questions, "+checked+" terms, "+presented+" displayed declarations, "+cases.length+" cases, worksheets, dependency paths, filters, clipboard, stale payload handling and manual at "+sizes.join(", ")+" px.");
  } finally {
    await browser.close();
  }
})().catch(err=>{console.error(err); process.exitCode=1;}).finally(()=>server.close());

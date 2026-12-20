// Local, read-only QA for a generated browser and its companion manual.
// Usage: node dashboard/browser-test.cjs PATH_TO_VERIFICATION [SCREENSHOT_DIRECTORY]
"use strict";
const assert = require("node:assert/strict");
const fs = require("node:fs");
const http = require("node:http");
const path = require("node:path");
const {chromium} = require("playwright-core");

if (!process.argv[2]) throw Error("Expected a generated verification directory.");
const folder = fs.realpathSync(process.argv[2]);
const snaps = process.argv[3];
const reg = JSON.parse(fs.readFileSync(path.join(folder,"register.json")));
const questions = Object.keys(reg.packets);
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
  const browser = await chromium.launch({executablePath:process.env.CHROMIUM_BIN||undefined,
                                         args:["--disable-dev-shm-usage"]});
  try {
    const ctx=await browser.newContext({viewport:{width:1380,height:1000}});
    await ctx.grantPermissions(["clipboard-read","clipboard-write"]);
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

    await show("#overview",".map");
    assert.equal(await page.locator(".question").count(),reg.summary.formal.open);
    await page.locator(".actions .button").click();
    await page.waitForSelector("#filters");
    assert.equal(await page.locator(".question").count(),questions.length);
    await page.selectOption("[name=formal]","open");
    assert.equal(await page.locator(".question").count(),reg.summary.formal.open);
    await page.fill("[name=q]","QuantumGoal");
    assert.ok(await page.locator('.question[href="#question/SEC-04"]').isVisible());
    await page.click("#clear");
    assert.equal(await page.locator(".question").count(),questions.length);
    await page.fill("[name=q]","NoSuchDeclaration123");
    await page.click("[data-reset]");
    assert.equal(await page.locator(".question").count(),questions.length);
    await page.click('a[href="#question/IMP-01"]');
    await page.waitForSelector(".expression pre");
    assert.ok((await page.textContent(".expression h3")).includes("Admission.agree"));
    await page.locator("[data-copy]").first().click();
    assert.equal(await page.evaluate(()=>navigator.clipboard.readText()),await page.locator(".expression pre code").first().textContent());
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

    // Every question must show its own primary declaration, assumptions and source.
    for (const [key,claim] of Object.entries(reg.packets)) {
      await page.evaluate(key=>location.hash="question/"+key,key);
      await page.waitForFunction(title=>document.querySelector(".principal h1")?.textContent===title,claim.title);
      assert.equal((await page.textContent(".expression h3")).trim(),claim.roots[0]);
      assert.equal(await page.locator(".definitions dt").count(),claim.trust.length+1);
      assert.ok((await page.locator(".kind-line .source").getAttribute("href")).includes(reg.source));
      await width(key);
    }
    for (const n of sizes) {
      await size(n);
      for (const [route,sel,label] of [
        ["#overview",".map","overview"],
        ["#questions",".questions","questions"],
        ["#question/SEC-02",".evidence-card","knowledge"],
        ["#lean/FlatContract.AuthorisationGoal.endorsements","h1.declaration-name","theorem"],
        ["#declarations",".declaration-rows","declarations"],
        ["#evidence",".detail .note","evidence"]
      ]) {
        await show(route,sel);
        if (label==="theorem") {
          await page.locator("details").last().locator("summary").click();
          await page.waitForSelector(".canonical pre");
        }
        await width(n+" "+label);
        if (n===1380||n===390) await image(label+"-"+n);
      }
      await page.goto(address+"manual/");
      assert.ok((await page.textContent("main")).includes("Recursion excluded"));
      assert.equal(await page.locator('main a[href*="#question/"]').count(),questions.length);
      await width("manual "+n);
      const over=await page.evaluate(()=>[...document.querySelectorAll("main,.content-wrapper,main section")]
        .filter(el=>el.scrollWidth>el.clientWidth+3).map(el=>el.className || el.tagName));
      assert.deepEqual(over,[],"overflow in manual at "+n);
      if (n===1380||n===390) await image("manual-"+n);
      await page.locator("main .section-toc a").first().click();
      assert.ok(await page.evaluate(()=>!!document.getElementById(decodeURIComponent(location.hash.slice(1)))));
      await page.locator('main a[href*="#question/APP-04"]').click();
      await page.waitForFunction(()=>document.querySelector(".principal h1")?.textContent==="What a valid fat pointer means");
    }
    assert.deepEqual(problems,[]);
    console.log("Verified "+questions.length+" question pages, declaration navigation, filters, hashes, clipboard and manual at "+sizes.join(", ")+" px.");
  } finally {
    await browser.close();
  }
})().catch(err=>{console.error(err); process.exitCode=1;}).finally(()=>server.close());

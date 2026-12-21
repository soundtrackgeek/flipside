import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import ts from "typescript";

// Exercise the real pipeline against deterministic Tauri snapshots without network requests.
function load(name, imports = {}) {
  const source = readFileSync(new URL("../src/lib/" + name + ".ts", import.meta.url), "utf8");
  const js = ts.transpileModule(source, { compilerOptions: {
    module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2021
  }}).outputText;
  const exports = {};
  new Function("require", "exports", "setTimeout", js)(key => imports[key], exports, queueMicrotask);
  return exports;
}
const album = { title:"Out of Control", artist:"Girls Aloud", year:2008, trackCount:3 };

function fixture() {
  const calls = [];
  let listener;
  const files = ["one","two"].flatMap(username => [1,2,3].map(i => ({
    id:username+i, username, filename:"album/"+i+".flac", extension:"flac", sizeBytes:100,
    slotFree:true, averageSpeed:1, queueLength:0,
  })));
  const commands = {
    getDeemixCredentialStatus: async () => ({ configured:false }),
    usenetSearch: async () => ({ results:["cd","cd","mp3","deluxe"].map(guid =>
      ({ guid, title:guid, downloadUrl:guid, matchScore:100 })) }),
    usenetScreenRelease: async () => ({ ok:true }),
    usenetEnqueueDownload: async ({ guid }) => {
      calls.push(guid);
      return { transfers:[{id:"old",guid,status:"failed"},{id:guid,guid,status:"queued"}] };
    },
    usenetTransfersSnapshot: async () => ({ transfers:[{ id:calls.at(-1), status:"failed", error:"PAR2 failed" }] }),
    searchStart:async id => listener({payload:{ snapshot:{clientId:id}, results:files, event:"completed" }}),
    searchStop:async()=>{}, searchClose:async()=>{},
    transferEnqueueRelease:async req => {
      calls.push(req.username);
      return {transfers:req.files.map(f=>({...f,username:req.username,releaseId:req.username,status:"queued"}))};
    },
    transfersSnapshot:async()=>({transfers:files.filter(f=>f.username===calls.at(-1)).map(f=>({
      releaseId:f.username,status:f.username==="one" && f.id==="one2" ? "failed" : "completed"
    }))}),
  };
  const events = { flipsideSoulseekSearch:{ listen:async fn => { listener=fn; return ()=>{}; } } };
  const api = load("autoGet",{"../bindings":{commands,events},"./format":load("format")});
  const deps = { setUsenet(){},setSoulseek(){},connection:()=>({state:"online"}) };
  const run = only => api.autoGet(album,deps,undefined,only);
  return {calls,commands,api,deps,run};
}

test("PAR2 failure advances once per GUID, then stops at completed MP3",async()=>{
  const {run,commands,calls} = fixture();
  const states = ["downloading","repairing","failed","extracting","completed"];
  commands.usenetTransfersSnapshot = async()=>({transfers:[{id:calls.at(-1),status:states.shift()}]});
  assert.equal((await run()).via,"usenet");
  assert.deepEqual(calls,["cd","mp3"]);
});
test("exhaust Usenet and retry a partially failed Soulseek folder",async()=>{
  const {run,calls,api} = fixture();
  assert.equal((await run()).via,"soulseek");
  assert.deepEqual(calls,["cd","mp3","deluxe","one","two"]);
  assert.equal(api.activeRuns().length,0);
});
test("provider-only stops when no releases remain",async()=>{
  const {run,calls} = fixture();
  assert.equal((await run("usenet")).via,null);
  assert.deepEqual(calls,["cd","mp3","deluxe"]);
});
test("paused peer is not retried and cancellation ends the run",async()=>{
  const {run,commands,calls} = fixture();
  let polls=0;
  commands.transfersSnapshot=async()=>({transfers:++polls===1 ? Array(3).fill({releaseId:"one",status:"paused"}) : []});
  assert.equal((await run("soulseek")).via,null);
  assert.equal(polls,2);
  assert.deepEqual(calls,["one"]);
});
test("duplicate requests and stop retries never queue another copy",async()=>{
  const {run,commands,calls,api} = fixture();
  commands.usenetTransfersSnapshot=async()=>{
    assert.match((await run()).message,/Already running/);
    api.activeRuns()[0].stop();
    return {transfers:[{id:"cd",status:"failed"}]};
  };
  await run();
  assert.deepEqual(calls,["cd"]);
});
test("screen and enqueue errors move to a different candidate",async()=>{
  const {run,commands,calls} = fixture();
  commands.usenetScreenRelease=async({guid})=>({ok:guid!=="cd"});
  commands.usenetEnqueueDownload=async({guid})=>{
    calls.push(guid);
    if(guid==="mp3") throw new Error("indexer unavailable");
    return {transfers:[{guid,id:guid,status:"completed"}]};
  };
  assert.equal((await run()).via,"usenet");
  assert.deepEqual(calls,["mp3","deluxe"]);
});
test("temporary queue read errors never cause a duplicate download",async()=>{
  const {run,commands,calls} = fixture();
  let polls=0;
  commands.usenetTransfersSnapshot=async()=>{
    if(!polls++) throw new Error("busy");
    return {transfers:[{id:"cd",status:"completed"}]};
  };
  assert.equal((await run()).via,"usenet");
  assert.deepEqual(calls,["cd"]);
});
test("all remaining peer failures end the run",async()=>{
  const {run,commands,calls} = fixture();
  commands.transfersSnapshot=async()=>({transfers:Array(3).fill({releaseId:calls.at(-1),status:"failed"})});
  assert.equal((await run()).via,null);
  assert.deepEqual(calls,["cd","mp3","deluxe","one","two"]);
});

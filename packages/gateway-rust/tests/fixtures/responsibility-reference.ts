// Compare the native responsibility store with the live implementation on a
// private in-memory database. All accounts and connector responses are fixtures.
import { responsibilitySchema } from "../../../shared/src/agent-autonomy.ts";
import { openDatabase, migrateDatabase } from "../../../gateway/src/db/connection.ts";
import { AgentWork, prompt, sourceKey } from "../../../gateway/src/services/agent-work.ts";
import { AgentSources } from "../../../gateway/src/services/agent-sources.ts";
import fixture from "../../../../tests/contract/agent-work.json" with { type: "json" };

const { sqlite } = await openDatabase(":memory:");
const log = console.log;
try {
  console.log = () => {};
  migrateDatabase(sqlite);
} finally {
  console.log = log;
}
const store = new AgentWork(sqlite, () => fixture.now);
for (const agent of ["manager","scheduler","accounts"]) {
  sqlite.prepare("INSERT INTO persona_agents VALUES(?,?,?,?)").run(agent,"owner",
    JSON.stringify({providerId:"jait",reportsToId:agent === "manager" ? null : "manager"}),"v1");
}
sqlite.exec("INSERT INTO team_rooms VALUES('room','owner','manager','{}')");
const rule = responsibilitySchema.parse(fixture.rule);
const created = store.create("owner","manager",rule)!;
const change = {user:"owner",resource:created.id,source:"webhook",item:"meeting",revision:"first"};
const inserted = [store.ingest(change),store.ingest(change)];
const work = store.claim(["webhook"])!;
const text = (result: string, extra = {}) => ({note:"checkpoint",result,...extra});
const ask = (question: string,agentId="scheduler") => ({agentId,question});
const samples = [
  text("  complete  "),text("\ufefftext\ufeff"),text("\ufeff"),text("\u0085"),text(""),
  text("😀".repeat(6000)),text("😀".repeat(6001)),text("result",{note:"😀".repeat(2001)}),
  ...[null,0,4,5,5.25,1440,1441,"12"].map(waitMinutes=>text("later",{waitMinutes})),
  text("on event",{waitForEvent:true}),text("invalid",{waitForEvent:null}),
  text("extra",{unexpected:true}),text("ask",{questions:[ask("\ufeff trim \ufeff")]}),
  text("ask",{questions:[ask("first"),ask("duplicate")]}),
  text("ask",{questions:[ask("first"),ask("foreign","unavailable")]}),
  text("ask",{questions:[ask("x".repeat(1501))]}),text("ask",{questions:[ask("  ")]}),
  fixture.consult,fixture.wait,fixture.answer
];
const outcomes = samples.map(answer => {
  sqlite.exec("SAVEPOINT candidate");
  const encoded = JSON.stringify(answer).replace('"waitMinutes":5}', '"waitMinutes":5.0}');
  let accepted = false;
  try {
    try { accepted = store.finish(work,encoded); } catch { /* rejected */ }
    const row = sqlite.prepare("SELECT state,due_ms AS due,substr(result,1,80) AS result,note_revision AS revision FROM agent_work WHERE id=?").get(work.id);
    const children = sqlite.prepare("SELECT agent_id AS agent,request FROM agent_work WHERE parent_id=? ORDER BY agent_id").all(work.id);
    return {encoded,accepted,row,children};
  } finally {
    sqlite.exec("ROLLBACK TO candidate; RELEASE candidate");
  }
});
const rules = [
  {source:"manual",purpose:"  plan  "},
  {source:"webhook",purpose:"\ufefftest",dailyRuns:48,leadMinutes:1440},
  ...[null,0,49,1.25,1].map(dailyRuns=>({source:"manual",purpose:"test",dailyRuns})),
  {source:"manual",purpose:"\u0085"},{source:"manual",purpose:"\ufeff "},
  {source:"manual",purpose:"test",quietStartUtc:4},
  {source:"manual",purpose:"test",quietStartUtc:1,quietEndUtc:22},
  {source:"manual",purpose:"test",unexpected:true},
  {source:"webhook",purpose:"test",peers:["scheduler","scheduler"],roomId:"room"},
  {source:"webhook",purpose:"test",peers:["manager"],roomId:"room"},
  {source:"webhook",purpose:"test",peers:["unavailable"],roomId:"room"},
  {source:"webhook",purpose:"test",peers:["scheduler"],roomId:" room "},
  {source:"manual",purpose:"test",expiresAt:fixture.now},
  {source:"manual",purpose:"test",expiresAt:fixture.now+1},
  {source:"email",purpose:"test",accountId:"unknown"},
  {source:"calendar",purpose:"test",accountId:"unknown",resource:"primary"},
  {source:"messenger",purpose:"test",accountId:"unknown",resource:"chat"},
  {source:"job",purpose:"test",resource:"unassigned"},
  fixture.rule
].map(input=>{
  const parsed = responsibilitySchema.safeParse(input);
  const local = new AgentSources(store,{});
  const status = !parsed.success ? 400 :
    !local.allowed("owner",parsed.data) || !store.validate("owner","manager",parsed.data) ? 403 : 200;
  return {input,status,rule:status===200 && parsed.success ? parsed.data:null};
});
const messages = [{id:"m",sender:"sender",timestamp:10,body:"😀".repeat(2001),own:false,
  failed:false,pending:false,unableToDecrypt:false}];
const room = {status:"ready",assistantAccess:true,session:{userId:"matrix"},selectedRoomId:"room",
  rooms:[{id:"room",hidden:false,membership:"join"}],
  messages:[...messages,...["own","failed","pending","unableToDecrypt"].map(k=>({...messages[0],id:k,[k]:true}))]};
const events = [
  {id:"a",calendarId:"primary",title:"First",start:"2027-02-01T04:30:00Z",description:"😀".repeat(1501)},
  {id:"b",calendarId:"primary",start:"2027-02-12",description:"Day"},
  {id:"c",calendarId:"primary",start:"2027-02-12",status:"cancelled"},
  {id:"d",calendarId:"other",start:"2027-02-12"},
  {id:"e",calendarId:"primary",start:"2020-01-01"},
];
const mail = [{id:"arrival",from:"fixture",subject:"Read me",date:"now",snippet:"Body"},{id:"draft",isDraft:true}];
const inputs = [
  {source:"email",accountId:"mail",data:{account:{userId:"owner",id:"mail"},messages:mail}},
  {source:"calendar",accountId:"calendar",resource:"primary",data:{account:{userId:"owner",id:"calendar"},events}},
  {source:"messenger",accountId:"matrix",resource:"room",data:room}
];
const snapshots = [];
for (const {data,...input} of inputs) {
  const sources = new AgentSources(store,{
    emailService:{listMessages:async()=>data},calendarService:{listEvents:async()=>data},
  } as unknown as AgentSources["deps"],{snapshot:()=>data} as unknown as AgentSources["messenger"]);
  const rule = responsibilitySchema.parse({...input,purpose:"proof"});
  const items = await sources["fetch"]("owner",rule);
  snapshots.push({rule,data,resource:sourceKey(rule,"sub"),items});
}
console.log(JSON.stringify({inserted,visibility:new AgentSources(store,{}).available(),
  prompt:JSON.parse(prompt(work,null)),deep:JSON.parse(prompt({...work,depth:3},null)),outcomes,rules,snapshots}));
sqlite.close();

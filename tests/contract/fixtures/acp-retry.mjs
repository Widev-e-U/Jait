import { appendFileSync } from 'node:fs';
import { createInterface } from 'node:readline';

const [scenario, tracePath] = process.argv.slice(2);
const send = fields => process.stdout.write(JSON.stringify({ jsonrpc: '2.0', ...fields }) + '\n');
const update = data => send({ method:'session/update', params:{ sessionId:'agent',update:data } });
let prompts = 0;
createInterface({ input: process.stdin }).on('line', line => {
  const request = JSON.parse(line);
  if (request.method === 'initialize') {
    send({ id: request.id, result: { protocolVersion: 1 } });
  } else if (request.method === 'session/new') {
    send({ id: request.id, result: { sessionId: 'agent' } });
  } else if (request.method === 'session/set_mode') {
    send({ id: request.id, result: {} });
  } else if (request.method === 'session/prompt') {
    appendFileSync(tracePath, 'prompt\n');
    if (++prompts > 1) {
      update({ sessionUpdate: 'agent_message_chunk', content: { type:'text', text:'settled' } });
      send({ id: request.id, result: { stopReason: 'end_turn' } });
      return;
    }
    if (scenario === 'metadata') {
      update({ sessionUpdate:'available_commands_update', availableCommands:[{ name:'compact', description:'Shorten history' }] });
    } else if (scenario === 'content') {
      update({ sessionUpdate:'agent_message_chunk', content:{ type:'text', text:'partial' } });
    } else if (scenario === 'approval') {
      send({ id:'fixture-approval', method:'session/request_permission', params:{ sessionId:'agent',
        toolCall:{ title:'Fixture approval' }, options:[{ optionId:'once', kind:'allow_once', name:'Allow once' }] } });
    }
    const message = scenario === 'cancel' ? 'Rate limited. Try again in 10 seconds.' : 'Rate limited. Try again in 20ms.';
    const fail = () => send({ id: request.id, error:{ code:-32000,message } });
    if (scenario === 'approval') setTimeout(fail, 150);
    else fail();
  }
});

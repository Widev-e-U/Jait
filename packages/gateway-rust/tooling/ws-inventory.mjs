// WebSocket candidates from the Node gateway, read with the TypeScript compiler API instead of regular expressions.
// Inbound candidates are the string arms of the hub's `switch (msg.type)`. Outbound candidates are the literal `type`
// values of object literals, so quoted keys, multi-line objects and conditional values are read, while comments,
// strings and interface fields are not. Literal types passed to a `broadcast*` helper are read from the call.
// Values that are not literals are returned as dynamic sites with the calls that enclose them, never dropped;
// api-inventory.mjs requires a reviewed reason for every dynamic site inside a send path.
// These are candidates, not proof of runtime parity. Hook-bus events (`hooks.emit`) are not frames and are not read.
import ts from 'typescript';

export function parseTs(fileName, text) {
  return ts.createSourceFile(fileName, text, ts.ScriptTarget.Latest, true);
}

const lineOf = (sf, node) => sf.getLineAndCharacterOfPosition(node.getStart(sf)).line + 1;

// Removes parentheses and type casts (`as`, `satisfies`, `<T>`, `!`) around an expression.
function unwrap(node) {
  let current = node;
  while (
    ts.isParenthesizedExpression(current) ||
    ts.isAsExpression(current) ||
    ts.isSatisfiesExpression(current) ||
    ts.isTypeAssertionExpression(current) ||
    ts.isNonNullExpression(current)
  ) {
    current = current.expression;
  }
  return current;
}

const isStringValue = (node) => ts.isStringLiteral(node) || ts.isNoSubstitutionTemplateLiteral(node);

// Classifies one `type` value into literals, `prefix.${variable}` templates or dynamic sites.
function classifyTypeValue(expression, sf, calls, out) {
  const node = unwrap(expression);
  if (isStringValue(node)) {
    out.literals.push({ value: node.text, line: lineOf(sf, node), calls });
  } else if (ts.isConditionalExpression(node)) {
    classifyTypeValue(node.whenTrue, sf, calls, out);
    classifyTypeValue(node.whenFalse, sf, calls, out);
  } else if (
    ts.isTemplateExpression(node) &&
    node.templateSpans.length === 1 &&
    node.head.text.endsWith('.') &&
    node.templateSpans[0].literal.text === '' &&
    ts.isIdentifier(unwrap(node.templateSpans[0].expression))
  ) {
    out.templates.push({
      prefix: node.head.text.slice(0, -1),
      variable: unwrap(node.templateSpans[0].expression).text,
      line: lineOf(sf, node),
      pos: node.getStart(sf),
    });
  } else {
    out.dynamic.push({ text: node.getText(sf), line: lineOf(sf, node), calls });
  }
}

const isTypeKey = (name) => (ts.isIdentifier(name) || ts.isStringLiteral(name)) && name.text === 'type';
const calleeText = (call, sf) => call.expression.getText(sf).slice(0, 60);

// The object literal a `const` in an enclosing block binds to `id`, declared before the use.
// `let`/`var`, destructuring and non-literal initializers stay unresolved (and fail closed).
function constObjectBinding(id) {
  for (let scope = id.parent; scope; scope = scope.parent) {
    if (!ts.isBlock(scope) && !ts.isSourceFile(scope) && !ts.isCaseClause(scope)) continue;
    for (const statement of scope.statements) {
      if (statement.pos >= id.pos) break;
      if (!ts.isVariableStatement(statement)
        || !(statement.declarationList.flags & ts.NodeFlags.Const)) continue;
      for (const declaration of statement.declarationList.declarations) {
        if (!ts.isIdentifier(declaration.name) || declaration.name.text !== id.text) continue;
        const init = declaration.initializer && unwrap(declaration.initializer);
        return init && ts.isObjectLiteralExpression(init) ? init : undefined;
      }
    }
  }
  return undefined;
}

// Every `type` property of an object literal in one source file (`{ type: ... }`, `{ "type": ... }`, `{ type }`).
// Each dynamic site carries `calls`, the callee text of every call that encloses it, so a frame sent by
// `this.send(ws, { type: x })` or `ws.send(JSON.stringify({ type: x }))` is recognisable.
export function objectTypeValues(sf) {
  const out = { literals: [], templates: [], dynamic: [] };
  const visit = (node, calls) => {
    let inner = calls;
    if (ts.isCallExpression(node)) inner = [...calls, calleeText(node, sf)];
    if (ts.isPropertyAssignment(node) && isTypeKey(node.name) && ts.isObjectLiteralExpression(node.parent)) {
      classifyTypeValue(node.initializer, sf, inner, out);
    } else if (ts.isShorthandPropertyAssignment(node) && node.name.text === 'type') {
      out.dynamic.push({ text: 'type', line: lineOf(sf, node), calls: inner });
    }
    ts.forEachChild(node, (child) => visit(child, inner));
  };
  visit(sf, []);
  return out;
}

// A reviewed builder returns exactly one object literal whose `type` values are literals.
function builderTypes(node, sf) {
  const returns = node.body?.statements.filter(ts.isReturnStatement);
  const result = returns?.length === 1 && returns[0].expression && unwrap(returns[0].expression);
  const types = [];
  if (!result || !ts.isObjectLiteralExpression(result)) return types;
  for (const prop of result.properties) {
    if (ts.isShorthandPropertyAssignment(prop) && prop.name.text === 'type') {
      throw new Error(`${sf.fileName}:${lineOf(sf, prop)}: unreviewed serialized frame type shorthand`);
    }
    if (!ts.isPropertyAssignment(prop) || !isTypeKey(prop.name)) continue;
    const out = { literals: [], templates: [], dynamic: [] };
    classifyTypeValue(prop.initializer, sf, [], out);
    if (out.templates.length || out.dynamic.length) {
      throw new Error(`${sf.fileName}:${lineOf(sf, prop)}: unreviewed serialized frame type ${prop.initializer.getText(sf)}`);
    }
    types.push(...out.literals.map((value) => value.value));
  }
  return types;
}

// Resolve reviewed frame builders at their exported declarations for a module that imports them.
export function exportedFrameBuilders(sf, names) {
  const found = new Map();
  for (const node of sf.statements) {
    if (!ts.isFunctionDeclaration(node) || !names.includes(node.name?.text)) continue;
    if (!node.modifiers?.some((modifier) => modifier.kind === ts.SyntaxKind.ExportKeyword)) continue;
    found.set(node.name.text, builderTypes(node, sf));
  }
  for (const name of names) {
    if (!found.get(name)?.length) throw new Error(`${sf.fileName}: review exported WebSocket frame builder ${name}`);
  }
  return found;
}

// This hook also sends resource.subscribe. Its local React reducer checks
// Update.type independently of the socket. Keep scanning every other receiver.
function localStreamAction(sf, node) {
  if (sf.fileName !== 'apps/web/src/hooks/useSessionStreaming.ts'
      || node.operatorToken.kind !== ts.SyntaxKind.EqualsEqualsEqualsToken
      || !isStringValue(node.right) || !['clear', 'reset', 'snapshot', 'start', 'stream'].includes(node.right.text)
      || !ts.isPropertyAccessExpression(node.left) || node.left.name.text !== 'type'
      || !ts.isIdentifier(node.left.expression) || node.left.expression.text !== 'update') return false;
  const fn = ts.findAncestor(node, ts.isFunctionLike);
  if (!fn || !ts.isFunctionDeclaration(fn) || fn.parent !== sf || fn.name?.text !== 'updateStreams') return false;
  const parameter = fn.parameters[1];
  return parameter?.name.getText(sf) === 'update' && parameter.type?.getText(sf) === 'Update';
}

// `send(JSON.stringify(frame))` can build a frame in a separate function. Resolve reviewed local
// builders at their declarations, and require review for any other computed argument of a socket send.
export function clientFrameLiterals(sf, frameBuilders = [], declared = new Map(), commandForwarder = false) {
  const consumed = [];
  const sent = [];
  // Reviewed builders imported from another module arrive pre-resolved from their declarations.
  const builders = new Map(declared);
  const usedBuilders = new Set();
  const isFrameType = (node) => ts.isPropertyAccessExpression(node) && node.name.text === 'type';
  const readLiteral = (node, values) => {
    const value = unwrap(node);
    if (isStringValue(value)) values.push(value.text);
  };
  const readObject = (node, values, forwarded = false) => {
    for (const prop of node.properties) {
      if (ts.isShorthandPropertyAssignment(prop) && prop.name.text === 'type') {
        if (forwarded) {
          // The node permissions hook forwards a parameter with a closed literal union.
          let scope = prop.parent;
          while (scope && !ts.isFunctionLike(scope)) scope = scope.parent;
          const type = scope?.parameters.find((param) => ts.isIdentifier(param.name) && param.name.text === 'type')?.type;
          if (type && ts.isUnionTypeNode(type) && type.types.every((member) => ts.isLiteralTypeNode(member) && isStringValue(member.literal))) {
            values.push(...type.types.map((member) => member.literal.text));
            continue;
          }
        }
        throw new Error(`${sf.fileName}:${lineOf(sf, prop)}: unreviewed serialized frame type shorthand`);
      }
      if (!ts.isPropertyAssignment(prop) || !isTypeKey(prop.name)) continue;
      const out = { literals: [], templates: [], dynamic: [] };
      classifyTypeValue(prop.initializer, sf, [], out);
      values.push(...out.literals.map((value) => value.value));
      if (out.templates.length || out.dynamic.length) {
        throw new Error(`${sf.fileName}:${lineOf(sf, prop)}: unreviewed serialized frame type ${prop.initializer.getText(sf)}`);
      }
    }
  };
  const visit = (node) => {
    if (ts.isBinaryExpression(node) && [
      ts.SyntaxKind.EqualsEqualsToken, ts.SyntaxKind.EqualsEqualsEqualsToken,
      ts.SyntaxKind.ExclamationEqualsToken, ts.SyntaxKind.ExclamationEqualsEqualsToken,
    ].includes(node.operatorToken.kind) && !localStreamAction(sf, node)) {
      if (isFrameType(unwrap(node.left))) readLiteral(node.right, consumed);
      if (isFrameType(unwrap(node.right))) readLiteral(node.left, consumed);
    } else if (ts.isCaseClause(node) && isFrameType(unwrap(node.parent.parent.expression))) {
      readLiteral(node.expression, consumed);
    } else if (ts.isCallExpression(node) && ts.isIdentifier(node.expression) && node.expression.text === 'sendGatewayCommand') {
      const arg = node.arguments[1] && unwrap(node.arguments[1]);
      if (!arg || !ts.isObjectLiteralExpression(arg)) {
        throw new Error(`${sf.fileName}:${lineOf(sf, node)}: unreviewed forwarded WebSocket command`);
      }
      readObject(arg, sent, true);
    } else if (ts.isCallExpression(node) && ts.isPropertyAccessExpression(node.expression)) {
      const { expression: receiver, name } = node.expression;
      if (name.text === 'includes' && ts.isArrayLiteralExpression(unwrap(receiver)) && node.arguments[0]
        && isFrameType(unwrap(node.arguments[0]))) {
        for (const value of unwrap(receiver).elements) readLiteral(value, consumed);
      }
      const parent = node.parent;
      if (name.text === 'stringify' && receiver.getText(sf) === 'JSON' && node.arguments[0]
        && ts.isCallExpression(parent) && ts.isPropertyAccessExpression(parent.expression)
        && parent.expression.name.text === 'send' && parent.arguments[0] === node) {
        const arg = unwrap(node.arguments[0]);
        const bound = ts.isIdentifier(arg) ? constObjectBinding(arg) : undefined;
        if (commandForwarder && ts.isIdentifier(arg) && arg.text === 'command'
          && parent.expression.expression.getText(sf) === 'connection.socket') {
          // The reviewed gateway-events transport sends the objects collected at its callers.
        } else if (ts.isObjectLiteralExpression(arg)) {
          readObject(arg, sent);
        } else if (bound) {
          // `const frame: T = { type: '…', … }; ws.send(JSON.stringify(frame))` reads like the inline form.
          readObject(bound, sent);
        } else {
          const helper = ts.isCallExpression(arg) && ts.isIdentifier(arg.expression) && arg.expression.text;
          if (!frameBuilders.includes(helper)) {
            throw new Error(`${sf.fileName}:${lineOf(sf, arg)}: unreviewed serialized WebSocket send ${arg.getText(sf)}`);
          }
          usedBuilders.add(helper);
        }
      }
    } else if (ts.isFunctionDeclaration(node) && frameBuilders.includes(node.name?.text)) {
      builders.set(node.name.text, builderTypes(node, sf));
    }
    ts.forEachChild(node, visit);
  };
  visit(sf);
  for (const helper of frameBuilders) {
    const types = builders.get(helper);
    if (!usedBuilders.has(helper) || !types?.length) throw new Error(`${sf.fileName}: review WebSocket frame builder ${helper}`);
    sent.push(...types);
  }
  return { consumed, sent };
}

export function stringLiteralUnion(sf, name) {
  const alias = sf.statements.find((node) => ts.isTypeAliasDeclaration(node) && node.name.text === name);
  const members = alias && ts.isUnionTypeNode(alias.type) ? alias.type.types : [];
  if (!members.length || members.some((member) => !ts.isLiteralTypeNode(member) || !isStringValue(member.literal))) {
    throw new Error(`${sf.fileName}: review ${name} as a literal union`);
  }
  return members.map((member) => member.literal.text);
}

// The `case` clauses of every `switch` whose discriminant text is `discriminant`. Each clause is a literal arm or a
// dynamic arm; `relayed` lists the literal arms whose body calls this.relayShareSignal(...), which forwards the frame.
export function switchArms(sf, discriminant) {
  const out = { literals: [], dynamic: [], relayed: [] };
  const visit = (node) => {
    if (ts.isSwitchStatement(node) && node.expression.getText(sf) === discriminant) {
      for (const clause of node.caseBlock.clauses) {
        if (!ts.isCaseClause(clause)) continue;
        const arm = unwrap(clause.expression);
        if (!isStringValue(arm)) {
          out.dynamic.push({ text: arm.getText(sf), line: lineOf(sf, clause) });
          continue;
        }
        out.literals.push({ value: arm.text, line: lineOf(sf, clause) });
        if (clauseCallsRelay(clause, sf)) out.relayed.push(arm.text);
      }
    }
    ts.forEachChild(node, visit);
  };
  visit(sf);
  return out;
}

function clauseCallsRelay(clause, sf) {
  let found = false;
  const visit = (node) => {
    if (found) return;
    if (ts.isCallExpression(node) && node.expression.getText(sf) === 'this.relayShareSignal') found = true;
    else ts.forEachChild(node, visit);
  };
  clause.statements.forEach((statement) => visit(statement));
  return found;
}

// String arguments of `broadcast*(...)` helper calls, such as `broadcast(userId, "chat.moved", payload)`. The helper
// writes its argument as the frame type, so the literal is a frame type even though no `type:` property names it.
export function broadcastHelperLiterals(sf) {
  const out = [];
  const visit = (node) => {
    if (ts.isCallExpression(node)) {
      const callee = ts.isPropertyAccessExpression(node.expression) ? node.expression.name.text : node.expression.getText(sf);
      if (/^broadcast\w*$/.test(callee)) {
        for (const arg of node.arguments) {
          if (isStringValue(arg)) out.push({ value: arg.text, line: lineOf(sf, arg), callee });
        }
      }
    }
    ts.forEachChild(node, visit);
  };
  visit(sf);
  return out;
}

// Lexical candidates for the hub: `nodeSource` is the text of packages/gateway/src/ws.ts and `rustSource` the Rust hub.
// Kept for the generator's unit tests; api-inventory.mjs builds the full list from every gateway source.
export function websocketCandidates(nodeSource, rustSource) {
  const sf = parseTs('ws.ts', nodeSource);
  const inbound = new Set(switchArms(sf, 'msg.type').literals.map((arm) => arm.value));
  const outbound = new Set(objectTypeValues(sf).literals.map((arm) => arm.value));
  const rustInbound = new Set();
  for (const arm of rustSource.matchAll(/("(?:[a-z][\w.:-]*)"(?:\s*\|\s*"(?:[a-z][\w.:-]*)")*)\s*=>/g)) {
    for (const value of arm[1].matchAll(/"([a-z][\w.:-]*)"/g)) rustInbound.add(value[1]);
  }
  const rustOutbound = new Set([...rustSource.matchAll(/["']type["']\s*:\s*["']([a-z][\w.:-]*)["']/g)].map((m) => m[1]));
  return [
    ...[...inbound].map((type) => ({ type, direction: 'client-to-server-candidate', rustReference: rustInbound.has(type) })),
    ...[...outbound].map((type) => ({ type, direction: 'server-to-client-candidate', rustReference: rustOutbound.has(type) })),
  ].sort((a, b) => a.direction.localeCompare(b.direction) || a.type.localeCompare(b.type));
}

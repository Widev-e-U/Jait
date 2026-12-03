// The Rust gateway embeds the TypeScript catalog without loading JavaScript at runtime.
import { readFileSync, writeFileSync } from 'node:fs';
import ts from 'typescript';

const source = new URL('../../gateway/src/services/orchestration/templates.ts', import.meta.url);
const output = new URL('../src/services/plan-templates.json', import.meta.url);
const file = ts.createSourceFile('templates.ts', readFileSync(source, 'utf8'), ts.ScriptTarget.Latest, true);

function literal(node) {
  if (ts.isStringLiteral(node)) return node.text;
  if (ts.isNumericLiteral(node)) return Number(node.text);
  if (node.kind === ts.SyntaxKind.TrueKeyword) return true;
  if (node.kind === ts.SyntaxKind.FalseKeyword) return false;
  if (node.kind === ts.SyntaxKind.NullKeyword) return null;
  if (ts.isArrayLiteralExpression(node)) return node.elements.map(literal);
  if (ts.isObjectLiteralExpression(node)) {
    return Object.fromEntries(node.properties.map((property) => {
      if (!ts.isPropertyAssignment(property) || !(ts.isIdentifier(property.name) || ts.isStringLiteral(property.name))) {
        throw new Error(`Unsupported plan template property: ${property.getText(file)}`);
      }
      return [property.name.text, literal(property.initializer)];
    }));
  }
  throw new Error(`Unsupported plan template expression: ${node.getText(file)}`);
}

const catalog = file.statements.filter(ts.isVariableStatement)
  .flatMap((statement) => [...statement.declarationList.declarations])
  .find((declaration) => ts.isIdentifier(declaration.name) && declaration.name.text === 'PLAN_TEMPLATES');
if (!catalog?.initializer || !ts.isArrayLiteralExpression(catalog.initializer)) {
  throw new Error('PLAN_TEMPLATES must be a static array');
}
const json = `${JSON.stringify({ templates: literal(catalog.initializer) }, null, 2)}\n`;
if (process.argv[2] === '--write') {
  writeFileSync(output, json);
} else if (readFileSync(output, 'utf8') !== json) {
  throw new Error('Plan catalog is stale. Run node tooling/plan-templates.mjs --write');
}

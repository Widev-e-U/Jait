#!/usr/bin/env node
import { spawnSync } from 'node:child_process';
import { existsSync, lstatSync, readdirSync, readFileSync, realpathSync, rmSync } from 'node:fs';
import { basename, dirname, isAbsolute, join, relative, resolve, sep } from 'node:path';
import { fileURLToPath } from 'node:url';

const ROOT = fileURLToPath(new URL('../', import.meta.url));

export const INSTALL_PHASES = Object.freeze([
  Object.freeze({
    name: 'web',
    omitPeer: true,
    filters: Object.freeze(['@jait/web', '@jait/shared', '@jait/api-client', '@jait/ui-shared']),
  }),
  Object.freeze({
    name: 'gateway',
    omitPeer: false,
    filters: Object.freeze(['@jait/gateway', '@jait/cli', '@jait/screen-share', '@jait/shared']),
  }),
]);

function isWithin(root, path) {
  const child = relative(root, path);
  return child === '' || (child !== '..' && !child.startsWith(`..${sep}`) && !isAbsolute(child));
}

function workspaceTargets(root, manifest) {
  if (manifest.name !== 'jait' || !Array.isArray(manifest.workspaces)) {
    throw new Error('Refusing to clean dependencies outside the Jait workspace root');
  }
  const absoluteRoot = resolve(root);
  const targets = [join(absoluteRoot, 'node_modules')];
  for (const value of manifest.workspaces) {
    if (typeof value !== 'string') throw new Error('Unsupported workspace pattern in package.json');
    const pattern = value.replaceAll('\\', '/');
    if (pattern.startsWith('/') || /^[A-Za-z]:\//.test(pattern)) {
      throw new Error(`Unsupported workspace pattern: ${value}`);
    }
    const parts = pattern.split('/').filter(Boolean);
    if (!parts.length || parts.some(part => part === '.' || part === '..' || part === 'node_modules')) {
      throw new Error(`Unsupported workspace pattern: ${value}`);
    }
    const stars = parts.flatMap((part, index) => part === '*' ? [index] : []);
    if (stars.length > 1 || (stars.length === 1 && stars[0] !== parts.length - 1) || parts.some(part => part !== '*' && ['*', '?', '[', ']'].some(character => part.includes(character)))) {
      throw new Error(`Unsupported workspace pattern: ${value}`);
    }
    const baseParts = stars.length ? parts.slice(0, -1) : parts;
    const base = resolve(absoluteRoot, ...baseParts);
    if (base === absoluteRoot || !isWithin(absoluteRoot, base)) {
      throw new Error(`Unsupported workspace pattern: ${value}`);
    }
    if (!stars.length) {
      if (existsSync(join(base, 'package.json'))) targets.push(join(base, 'node_modules'));
      continue;
    }
    let entries;
    try {
      entries = readdirSync(base, { withFileTypes: true });
    } catch (error) {
      if (error.code === 'ENOENT') continue;
      throw error;
    }
    for (const entry of entries) {
      if (!entry.isDirectory() || entry.name === 'node_modules') continue;
      if (existsSync(join(base, entry.name, 'package.json'))) targets.push(join(base, entry.name, 'node_modules'));
    }
  }
  return [...new Set(targets)];
}

function safeExistingDirectory(root, lexicalRoot, target) {
  if (basename(target) !== 'node_modules') throw new Error(`Refusing unexpected dependency path: ${target}`);
  const lexicalParent = dirname(target);
  if (!isWithin(lexicalRoot, lexicalParent)) throw new Error(`Refusing dependency path outside the workspace: ${target}`);
  let current = lexicalRoot;
  for (const part of relative(lexicalRoot, lexicalParent).split(sep)) {
    if (!part) continue;
    current = join(current, part);
    let parentStat;
    try {
      parentStat = lstatSync(current);
    } catch (error) {
      if (error.code === 'ENOENT') return false;
      throw error;
    }
    if (parentStat.isSymbolicLink()) throw new Error(`Refusing symlinked workspace path: ${current}`);
    if (!parentStat.isDirectory()) throw new Error(`Refusing non-directory workspace path: ${current}`);
  }
  let parent;
  try {
    parent = realpathSync(lexicalParent);
  } catch (error) {
    if (error.code === 'ENOENT') return false;
    throw error;
  }
  if (!isWithin(root, parent)) throw new Error(`Refusing dependency path outside the workspace: ${target}`);
  let stat;
  try {
    stat = lstatSync(target);
  } catch (error) {
    if (error.code === 'ENOENT') return false;
    throw error;
  }
  if (stat.isSymbolicLink()) throw new Error(`Refusing symlinked dependency directory: ${target}`);
  if (!stat.isDirectory()) throw new Error(`Refusing non-directory dependency path: ${target}`);
  return true;
}

export function dependencyDirectories(root) {
  const absoluteRoot = resolve(root);
  const manifest = JSON.parse(readFileSync(join(absoluteRoot, 'package.json'), 'utf8'));
  return workspaceTargets(absoluteRoot, manifest);
}

export function cleanDependencyDirectories(root, { remove = rmSync } = {}) {
  const absoluteRoot = resolve(root);
  const realRoot = realpathSync(absoluteRoot);
  const candidates = dependencyDirectories(absoluteRoot);
  // Validate every candidate before removing the first one, so an unsafe
  // workspace or symlink cannot leave a partially cleaned installation.
  const targets = candidates.filter(target => safeExistingDirectory(realRoot, absoluteRoot, target));
  for (const target of targets) remove(target, { recursive: true, force: true });
  return targets;
}

export function phaseArguments(root, phase) {
  const args = ['install', '--cwd', resolve(root), '--frozen-lockfile'];
  if (phase.omitPeer) args.push('--omit=peer');
  for (const filter of phase.filters) args.push('--filter', filter);
  return args;
}

export function installDesktop({ root = ROOT, clean = cleanDependencyDirectories, spawn = spawnSync } = {}) {
  const absoluteRoot = resolve(root);
  const removed = clean(absoluteRoot) ?? [];
  console.log(`[install:desktop] removed ${removed.length} generated dependency directories`);
  for (const phase of INSTALL_PHASES) {
    console.log(`[install:desktop] installing ${phase.name} dependencies`);
    const result = spawn('bun', phaseArguments(absoluteRoot, phase), { cwd: absoluteRoot, stdio: 'inherit' });
    if (result.error) throw result.error;
    if (result.status !== 0) {
      throw new Error(`Desktop install ${phase.name} phase failed (${result.signal ?? `exit code ${result.status}`})`);
    }
  }
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) installDesktop();

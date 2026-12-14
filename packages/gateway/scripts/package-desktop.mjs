/** Stage the installed, lockfile-resolved production dependency graph on the target OS.
 * Run with Node after building shared, screen-share, gateway, and web.
 * No symlinks or dependency installation are required on the user's computer.
 */
import { cpSync, existsSync, mkdirSync, readFileSync, realpathSync, readdirSync, rmSync, writeFileSync, chmodSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = resolve(dirname(fileURLToPath(import.meta.url)), '../../..');
const output = join(root, 'apps/desktop/src-tauri/gateway');
if (process.release.name !== 'node' || Number(process.versions.node.split('.')[0]) < 22) throw new Error('Package with Node 22 or newer on the target OS');
rmSync(output, { recursive: true, force: true });
mkdirSync(join(output, 'runtime'), { recursive: true });
const runtime = join(output, 'runtime', process.platform === 'win32' ? 'node.exe' : 'node');
cpSync(process.execPath, runtime);
chmodSync(runtime, 0o755);
const rootModules = join(output, 'node_modules');
const hoisted = new Map();
const { platform, arch } = process;
const libc = platform === 'linux'
  ? (process.report.getReport().header.glibcVersionRuntime ? 'glibc' : 'musl')
  : undefined;

function supportsTarget(constraints, target) {
  if (!constraints?.length || target === undefined) return true;
  if (constraints.includes(`!${target}`)) return false;
  return constraints.every(value => value.startsWith('!')) || constraints.includes(target) || constraints.includes('any');
}
let count = 0;
function dependencyPath(from, name) {
  for (let base = from; ; base = dirname(base)) {
    const path = join(base, 'node_modules', name);
    if (existsSync(join(path, 'package.json'))) return realpathSync(path);
    if (dirname(base) === base) return null;
  }
}
function install(source, name, parentModules, ancestors = new Map(), optional = false) {
  const src = realpathSync(source);
  const pkg = JSON.parse(readFileSync(join(src, 'package.json'), 'utf8'));
  if (optional && (!supportsTarget(pkg.os, platform) || !supportsTarget(pkg.cpu, arch) || !supportsTarget(pkg.libc, libc))) return;
  // Use the dependency name because native npm aliases can share a manifest name.
  if (ancestors.get(name) === src) return;
  if (!ancestors.has(name) && hoisted.get(name) === src) return;
  const modules = !hoisted.has(name) ? rootModules : parentModules;
  const dest = join(modules, name);
  if (modules === rootModules) hoisted.set(name, src);
  mkdirSync(dest, { recursive: true });
  const workspace = src.startsWith(join(root, 'packages'));
  const entries = workspace ? ['package.json', ...(pkg.files ?? ['dist'])] : readdirSync(src).filter(n => n !== 'node_modules' && n !== '.git');
  for (const entry of entries) {
    // node-pty only searches the current target's prebuilds and local builds.
    const relativePath = pkg.name === 'node-pty' && entry === 'prebuilds' ? join(entry, `${platform}-${arch}`) : entry;
    if (!existsSync(join(src, relativePath))) continue;
    cpSync(join(src, relativePath), join(dest, relativePath), {
      recursive: true,
      dereference: true,
      filter: pkg.name === 'node-pty' ? path => !path.endsWith('.pdb') : undefined,
    });
  }
  if (workspace && !existsSync(join(dest, 'dist/index.js'))) throw new Error(`Build ${pkg.name} before packaging`);
  const chain = new Map(ancestors).set(name, src);
  const dependencies = { ...pkg.peerDependencies, ...pkg.dependencies, ...pkg.optionalDependencies };
  for (const dependencyName of Object.keys(dependencies)) {
    const optional = dependencyName in (pkg.optionalDependencies ?? {}) || pkg.peerDependenciesMeta?.[dependencyName]?.optional;
    const dep = dependencyPath(src, dependencyName);
    if (!dep) {
      if (optional) continue;
      throw new Error(`Missing dependency ${pkg.name} -> ${dependencyName}`);
    }
    install(dep, dependencyName, join(dest, 'node_modules'), chain, optional);
  }
  count++;
}
install(join(root, 'packages/gateway'), '@jait/gateway', rootModules);
writeFileSync(join(output, 'manifest.json'), JSON.stringify({
  platform: process.platform, arch: process.arch, node: process.versions.node,
  gateway: JSON.parse(readFileSync(join(root, 'packages/gateway/package.json'))).version,
}, null, 2));
console.log(`Packaged ${count} production packages and Node ${process.versions.node} for ${process.platform}-${process.arch}`);

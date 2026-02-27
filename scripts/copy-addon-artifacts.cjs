#!/usr/bin/env node

const cp = require('node:child_process');
const fs = require('node:fs');
const path = require('node:path');

const repoRoot = path.resolve(__dirname, '..');
const addonBuildDir = path.resolve(repoRoot, 'addon/build/Release');
const addonNode = path.join(addonBuildDir, 'chiaki_addon.node');
const distAddonDir = path.resolve(repoRoot, 'dist', 'addon');

if (!exists(addonNode)) {
  console.error('[copy-addon] 未找到 addon 二进制，请先执行 npm run addon:build');
  process.exit(1);
}

ensureDir(distAddonDir);
copyFile(addonNode, path.join(distAddonDir, path.basename(addonNode)));

const linkLib = resolveLinkLibrary();
const runtimeCandidates = collectRuntimeLibraries(linkLib);
for (const libPath of runtimeCandidates) {
  copyFile(libPath, path.join(distAddonDir, path.basename(libPath)));
}

console.log('[copy-addon] 完成');

function resolveLinkLibrary() {
  try {
    const resolved = cp
      .execFileSync('node', [path.resolve(repoRoot, 'addon/scripts/resolve-chiaki-lib.cjs')], {
        encoding: 'utf8',
      })
      .trim();
    return resolved || null;
  } catch {
    // 允许静态链接场景继续执行
    return null;
  }
}

function collectRuntimeLibraries(linkLib) {
  const target = resolveTarget();
  const dynamicExt = target === 'windows' ? '.dll' : target === 'macos' ? '.dylib' : '.so';

  const searchDirs = [
    path.resolve(repoRoot, 'build-libchiaki', target, 'lib'),
    path.resolve(repoRoot, 'build-libchiaki', 'host', 'lib'),
    path.resolve(repoRoot, 'build-libchiaki', 'lib'),
    addonBuildDir,
  ];

  if (linkLib) {
    searchDirs.unshift(path.dirname(linkLib));
  }

  const runtimeLibs = [];
  for (const dir of dedupe(searchDirs)) {
    if (!isDirectory(dir)) continue;
    for (const item of fs.readdirSync(dir, { withFileTypes: true })) {
      if (!item.isFile()) continue;
      const filePath = path.join(dir, item.name);
      if (isRuntimeLib(item.name, dynamicExt, target)) {
        runtimeLibs.push(filePath);
      }
    }
  }

  return dedupe(runtimeLibs);
}

function resolveTarget() {
  const raw = (process.env.CHIAKI_LIB_TARGET || 'host').toLowerCase();
  if (raw === 'host') {
    if (process.platform === 'darwin') return 'macos';
    if (process.platform === 'win32') return 'windows';
    return 'linux';
  }
  if (raw === 'mac' || raw === 'darwin') return 'macos';
  if (raw === 'win' || raw === 'win32') return 'windows';
  if (raw === 'linux') return 'linux';
  return raw;
}

function isRuntimeLib(fileName, ext, target) {
  const lower = fileName.toLowerCase();
  const nameMatched =
    lower.startsWith('libchiaki') ||
    lower.startsWith('chiaki');

  if (!nameMatched) {
    return false;
  }

  if (target === 'linux') {
    return lower.endsWith(ext) || lower.includes(ext + '.');
  }

  return lower.endsWith(ext);
}

function ensureDir(dirPath) {
  fs.mkdirSync(dirPath, { recursive: true });
}

function copyFile(src, dst) {
  fs.copyFileSync(src, dst);
  console.log(`[copy-addon] ${src} -> ${dst}`);
}

function exists(filePath) {
  try {
    fs.accessSync(filePath);
    return true;
  } catch {
    return false;
  }
}

function isDirectory(dirPath) {
  try {
    return fs.statSync(dirPath).isDirectory();
  } catch {
    return false;
  }
}

function dedupe(items) {
  const set = new Set();
  const out = [];
  for (const item of items) {
    if (set.has(item)) continue;
    set.add(item);
    out.push(item);
  }
  return out;
}

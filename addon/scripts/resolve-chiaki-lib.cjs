#!/usr/bin/env node

const fs = require('node:fs');
const path = require('node:path');

const rootDir = path.resolve(__dirname, '../..');
const envFile = process.env.CHIAKI_LIB_FILE;

if (envFile) {
  const resolved = path.resolve(envFile);
  if (isFile(resolved)) {
    process.stdout.write(resolved);
    process.exit(0);
  }
}

const target = resolveTarget();
const candidates = buildCandidates(target);

for (const relativePath of candidates) {
  const absolutePath = path.resolve(rootDir, relativePath);
  if (isFile(absolutePath)) {
    process.stdout.write(absolutePath);
    process.exit(0);
  }
}

process.stderr.write(
  [
    '[chiaki_addon] 未找到可链接的 chiaki 库文件。',
    `目标: ${target}`,
    `平台: ${process.platform}`,
    `仓库根目录: ${rootDir}`,
    `已尝试: ${candidates.map((item) => path.resolve(rootDir, item)).join(', ')}`,
    '请先执行 npm run lib:build，或设置 CHIAKI_LIB_FILE 指向库文件。',
  ].join('\n'),
);
process.exit(1);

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

function buildCandidates(targetName) {
  const map = {
    macos: [
      'build-libchiaki/macos/lib/libchiaki.dylib',
      'build-libchiaki/macos/lib/libchiaki.a',
      'build-libchiaki/host/lib/libchiaki.dylib',
      'build-libchiaki/host/lib/libchiaki.a',
      'build-libchiaki/lib/libchiaki.dylib',
      'build-libchiaki/lib/libchiaki.a',
      'vendor/chiaki-ng/build/lib/libchiaki.dylib',
      'vendor/chiaki-ng/build/libchiaki.dylib',
      'build/libchiaki.dylib',
      'build/lib/libchiaki.dylib',
      'build/libchiaki.a',
      'build/lib/libchiaki.a',
    ],
    linux: [
      'build-libchiaki/linux/lib/libchiaki.so',
      'build-libchiaki/linux/lib/libchiaki.a',
      'build-libchiaki/host/lib/libchiaki.so',
      'build-libchiaki/host/lib/libchiaki.a',
      'build-libchiaki/lib/libchiaki.so',
      'build-libchiaki/lib/libchiaki.a',
      'vendor/chiaki-ng/build/lib/libchiaki.so',
      'vendor/chiaki-ng/build/libchiaki.so',
      'build/libchiaki.so',
      'build/lib/libchiaki.so',
      'build/libchiaki.a',
      'build/lib/libchiaki.a',
    ],
    windows: [
      'build-libchiaki/windows/lib/chiaki.lib',
      'build-libchiaki/windows/lib/libchiaki.lib',
      'build-libchiaki/host/lib/chiaki.lib',
      'build-libchiaki/host/lib/libchiaki.lib',
      'build-libchiaki/lib/chiaki.lib',
      'build-libchiaki/lib/libchiaki.lib',
      'vendor/chiaki-ng/build/Release/chiaki.lib',
      'vendor/chiaki-ng/build/lib/Release/chiaki.lib',
      'build/Release/chiaki.lib',
      'build/lib/Release/chiaki.lib',
      'build/chiaki.lib',
    ],
  };

  return map[targetName] || [];
}

function isFile(filePath) {
  try {
    return fs.statSync(filePath).isFile();
  } catch {
    return false;
  }
}

#!/usr/bin/env node

const cp = require('node:child_process');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');

const rootDir = path.resolve(__dirname, '..');
const sourceDir = resolveSourceDir();
const hostTarget = platformToTarget(process.platform);
const argv = process.argv.slice(2);

const parsedTargets = parseTargets(argv, hostTarget);
if (parsedTargets.length === 0) {
  console.error('[chiaki-lib] 未解析到任何构建目标');
  process.exit(1);
}

for (const target of parsedTargets) {
  buildForTarget(target);
}

function resolveSourceDir() {
  const submoduleDir = path.resolve(rootDir, 'vendor/chiaki-ng');
  if (isDirectory(submoduleDir) && isFile(path.join(submoduleDir, 'CMakeLists.txt'))) {
    return submoduleDir;
  }

  const parentDir = path.resolve(rootDir, '..');
  if (isFile(path.join(parentDir, 'CMakeLists.txt'))) {
    return parentDir;
  }

  console.error('[chiaki-lib] 源码目录不存在，请先执行 npm run submodule:init');
  process.exit(1);
}

function buildForTarget(target) {
  const isHostTarget = target === hostTarget;
  const targetBuildDir = path.resolve(rootDir, 'build-libchiaki', target);
  const targetOutDir = path.join(targetBuildDir, 'lib');
  ensureDir(targetBuildDir);
  ensureDir(targetOutDir);

  const buildType = process.env.BUILD_TYPE || 'Release';
  const configureArgs = [
    '-S',
    sourceDir,
    '-B',
    targetBuildDir,
    '-DCMAKE_BUILD_TYPE=' + buildType,
    '-DCHIAKI_ENABLE_GUI=OFF',
    '-DCHIAKI_ENABLE_CLI=OFF',
    '-DCHIAKI_ENABLE_TESTS=OFF',
    '-DCHIAKI_ENABLE_BOREALIS=OFF',
    '-DCHIAKI_ENABLE_ANDROID=OFF',
    '-DCHIAKI_ENABLE_STEAMDECK_NATIVE=OFF',
    '-DCHIAKI_ENABLE_STEAM_SHORTCUT=OFF',
    '-DCHIAKI_ENABLE_FFMPEG_DECODER=OFF',
  ];

  // 跨平台构建通过环境变量提供 toolchain，避免把平台细节硬编码进脚本
  applyTargetEnvArgs(configureArgs, target, isHostTarget);

  const buildArgs = [
    '--build',
    targetBuildDir,
    '--target',
    'chiaki-lib',
    '--config',
    buildType,
    '-j',
    String(Math.max(2, os.cpus().length - 1)),
  ];

  console.log(`[chiaki-lib] 开始构建目标: ${target}`);
  run('cmake', configureArgs);
  run('cmake', buildArgs);

  const artifacts = collectArtifacts(targetBuildDir, target);
  if (!artifacts.linkLib && artifacts.dynamicLibs.length === 0) {
    console.error(`[chiaki-lib] 未找到构建产物，目标: ${target}`);
    process.exit(1);
  }

  if (artifacts.linkLib) {
    const linkDest = path.join(targetOutDir, path.basename(artifacts.linkLib));
    copyFile(artifacts.linkLib, linkDest);
  }

  for (const file of artifacts.dynamicLibs) {
    const runtimeDest = path.join(targetOutDir, path.basename(file));
    copyFile(file, runtimeDest);
  }

  // 仅本机构建需要立即投递到 Electron 运行目录
  if (isHostTarget) {
    copyRuntimeToElectronDirs(artifacts.dynamicLibs);
  }

  console.log(`[chiaki-lib] 目标 ${target} 完成，输出目录: ${targetOutDir}`);
}

function parseTargets(args, fallbackTarget) {
  const targetArg = args.find((item) => item.startsWith('--target='));
  const raw = targetArg ? targetArg.slice('--target='.length).trim() : 'host';
  if (raw === 'all') {
    return ['macos', 'windows', 'linux'];
  }

  if (raw === 'host') {
    return [fallbackTarget];
  }

  const result = [];
  for (const part of raw.split(',')) {
    const normalized = normalizeTarget(part.trim());
    if (!normalized) {
      console.error(`[chiaki-lib] 不支持的 target: ${part}`);
      process.exit(1);
    }
    if (!result.includes(normalized)) {
      result.push(normalized);
    }
  }
  return result;
}

function normalizeTarget(value) {
  const aliases = {
    macos: 'macos',
    mac: 'macos',
    darwin: 'macos',
    windows: 'windows',
    win: 'windows',
    win32: 'windows',
    linux: 'linux',
  };
  return aliases[value] || null;
}

function platformToTarget(platform) {
  if (platform === 'darwin') return 'macos';
  if (platform === 'win32') return 'windows';
  return 'linux';
}

function applyTargetEnvArgs(configureArgs, target, isHostTarget) {
  const upper = target.toUpperCase();
  const toolchainFile = process.env[`CMAKE_TOOLCHAIN_FILE_${upper}`] || process.env.CMAKE_TOOLCHAIN_FILE;
  const generator = process.env[`CMAKE_GENERATOR_${upper}`] || process.env.CMAKE_GENERATOR;
  const extraArgsRaw = process.env[`CHIAKI_CMAKE_ARGS_${upper}`] || process.env.CHIAKI_CMAKE_ARGS;

  if (!isHostTarget && !toolchainFile) {
    console.error(
      [
        `[chiaki-lib] 目标 ${target} 非本机构建，需要提供 toolchain。`,
        `请设置环境变量 CMAKE_TOOLCHAIN_FILE_${upper}（或通用 CMAKE_TOOLCHAIN_FILE）。`,
      ].join('\n'),
    );
    process.exit(1);
  }

  if (toolchainFile) {
    configureArgs.push('-DCMAKE_TOOLCHAIN_FILE=' + toolchainFile);
  }

  if (generator) {
    configureArgs.push('-G', generator);
  }

  if (extraArgsRaw) {
    for (const arg of splitArgs(extraArgsRaw)) {
      configureArgs.push(arg);
    }
  }
}

function splitArgs(raw) {
  return raw
    .split(' ')
    .map((item) => item.trim())
    .filter(Boolean);
}

function collectArtifacts(buildDir, target) {
  const linkExtensions = target === 'windows' ? ['.lib'] : target === 'macos' ? ['.dylib', '.a'] : ['.so', '.a'];
  const dynamicExtensions = target === 'windows' ? ['.dll'] : target === 'macos' ? ['.dylib'] : ['.so'];
  const names = ['libchiaki', 'chiaki'];

  const allFiles = walkFiles(buildDir);

  let linkLib = null;
  for (const filePath of allFiles) {
    const base = path.basename(filePath);
    if (matchesNameWithExt(base, names, linkExtensions)) {
      linkLib = filePath;
      break;
    }
  }

  const dynamicLibs = [];
  for (const filePath of allFiles) {
    const base = path.basename(filePath);
    if (matchesDynamicName(base, names, dynamicExtensions, target)) {
      dynamicLibs.push(filePath);
    }
  }

  return {
    linkLib,
    dynamicLibs: dedupe(dynamicLibs),
  };
}

function matchesNameWithExt(fileName, names, exts) {
  for (const name of names) {
    for (const ext of exts) {
      if (fileName === name + ext) {
        return true;
      }
    }
  }
  return false;
}

function matchesDynamicName(fileName, names, exts, target) {
  if (target === 'linux') {
    for (const name of names) {
      for (const ext of exts) {
        if (fileName === name + ext || fileName.startsWith(name + ext + '.')) {
          return true;
        }
      }
    }
    return false;
  }
  return matchesNameWithExt(fileName, names, exts);
}

function copyRuntimeToElectronDirs(dynamicLibs) {
  if (dynamicLibs.length === 0) {
    return;
  }

  const runtimeDirs = [
    path.resolve(rootDir, 'addon', 'build', 'Release'),
    path.resolve(rootDir, 'dist', 'addon'),
  ];

  for (const dir of runtimeDirs) {
    ensureDir(dir);
    for (const libFile of dynamicLibs) {
      const destination = path.join(dir, path.basename(libFile));
      copyFile(libFile, destination);
    }
  }
}

function walkFiles(root) {
  const files = [];
  const stack = [root];

  while (stack.length > 0) {
    const current = stack.pop();
    for (const item of fs.readdirSync(current, { withFileTypes: true })) {
      const fullPath = path.join(current, item.name);
      if (item.isDirectory()) {
        stack.push(fullPath);
      } else {
        files.push(fullPath);
      }
    }
  }

  return files;
}

function dedupe(values) {
  const seen = new Set();
  const result = [];
  for (const value of values) {
    if (seen.has(value)) continue;
    seen.add(value);
    result.push(value);
  }
  return result;
}

function run(command, args) {
  console.log(`[exec] ${command} ${args.join(' ')}`);
  cp.execFileSync(command, args, {
    cwd: rootDir,
    stdio: 'inherit',
  });
}

function ensureDir(dirPath) {
  fs.mkdirSync(dirPath, { recursive: true });
}

function copyFile(src, dest) {
  if (path.resolve(src) === path.resolve(dest)) {
    return;
  }
  fs.copyFileSync(src, dest);
  console.log(`[chiaki-lib] 复制: ${src} -> ${dest}`);
}

function isFile(filePath) {
  try {
    return fs.statSync(filePath).isFile();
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

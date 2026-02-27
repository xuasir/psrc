#!/usr/bin/env node

const cp = require('node:child_process');
const path = require('node:path');

const rootDir = path.resolve(__dirname, '..');

function run(command, args) {
  const cmdText = `${command} ${args.join(' ')}`;
  console.log(`[submodule:init] ${cmdText}`);
  cp.execFileSync(command, args, {
    cwd: rootDir,
    stdio: 'inherit',
  });
}

try {
  // 先同步配置，避免 .gitmodules 变更后 URL 未更新
  run('git', ['submodule', 'sync', '--recursive']);
  // 递归初始化，确保子模块内嵌套子模块也被拉取
  run('git', ['submodule', 'update', '--init', '--recursive']);
  console.log('[submodule:init] 完成');
} catch (error) {
  console.error('[submodule:init] 执行失败');
  process.exit(error && typeof error.status === 'number' ? error.status : 1);
}

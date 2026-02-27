import { existsSync } from 'node:fs';
import { resolve } from 'node:path';
import { CHIAKI_METHODS, type ChiakiMethodName } from '../shared/chiaki-api';

type NativeAddon = Partial<Record<ChiakiMethodName, (...args: unknown[]) => unknown>>;

const CHIAKI_METHOD_SET = new Set<string>(CHIAKI_METHODS);

function pickFirstExisting(paths: string[]): string | null {
  for (const p of paths) {
    if (existsSync(p)) {
      return p;
    }
  }
  return null;
}

function getAddonPath(): string {
  // 兼容 dev/build 两种运行目录
  const candidates = [
    // 打包产物（electron-vite build 后 copy 到 dist/addon）
    resolve(__dirname, '../addon/chiaki_addon.node'),
    resolve(process.cwd(), 'dist/addon/chiaki_addon.node'),
    resolve(process.cwd(), 'addon/build/Release/chiaki_addon.node'),
    resolve(__dirname, '../../addon/build/Release/chiaki_addon.node'),
    resolve(__dirname, '../../../addon/build/Release/chiaki_addon.node'),
  ];
  const addonPath = pickFirstExisting(candidates);
  if (!addonPath) {
    throw new Error(
      `未找到 addon 二进制，请先运行 npm run addon:build。候选路径: ${candidates.join(', ')}`,
    );
  }
  return addonPath;
}

export class ChiakiAddonBridge {
  private readonly native: NativeAddon;

  constructor() {
    // eslint-disable-next-line @typescript-eslint/no-var-requires
    this.native = require(getAddonPath()) as NativeAddon;
  }

  // 通用桥接入口，避免每次新增 lib API 都要改 IPC 层
  call(method: string, ...args: unknown[]) {
    if (!CHIAKI_METHOD_SET.has(method)) {
      throw new Error(`addon 方法不在白名单中: ${method}`);
    }
    const typedMethod = method as ChiakiMethodName;
    const fn = this.native[typedMethod];
    if (typeof fn !== 'function') {
      throw new Error(`addon 方法不存在: ${method}`);
    }
    return fn(...args);
  }
}

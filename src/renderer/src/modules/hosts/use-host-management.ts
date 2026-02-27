import { computed, reactive, ref, watch } from 'vue';
import type { ChiakiDiscoveryHostSnapshot } from '../../../../shared/chiaki-api';
import { useDiscoveryModule } from '../discovery/use-discovery-module';

export interface ManualHostItem {
  id: string;
  name: string;
  address: string;
  target: number;
  credential: string;
  createdAt: number;
}

interface HostStorageData {
  manualHosts: ManualHostItem[];
  hiddenHostKeys: string[];
}

type HostSource = 'manual' | 'discovered' | 'manual+discovered';

export interface HostViewItem {
  id: string;
  manualId: string | null;
  source: HostSource;
  name: string;
  address: string;
  ps5: boolean;
  discovered: boolean;
  stateText: string;
  hostId: string;
  target: number;
  runningAppName: string;
  credential: string;
}

const STORAGE_KEY = 'chiaki.gui.hosts.v1';

function normalizeError(error: unknown): string {
  if (error instanceof Error) {
    return error.message;
  }
  return String(error);
}

function safeParseStorage(raw: string | null): HostStorageData {
  if (!raw) {
    return { manualHosts: [], hiddenHostKeys: [] };
  }
  try {
    const parsed = JSON.parse(raw) as Partial<HostStorageData>;
    const manualHosts = Array.isArray(parsed.manualHosts) ? parsed.manualHosts : [];
    const hiddenHostKeys = Array.isArray(parsed.hiddenHostKeys) ? parsed.hiddenHostKeys : [];
    return { manualHosts, hiddenHostKeys };
  } catch {
    return { manualHosts: [], hiddenHostKeys: [] };
  }
}

function discoveryHostKey(host: ChiakiDiscoveryHostSnapshot): string {
  return host.hostId || `${host.hostAddr}:${host.hostRequestPort}`;
}

const discovery = useDiscoveryModule();
const status = ref('就绪');
const manualHosts = ref<ManualHostItem[]>([]);
const hiddenHostKeySet = reactive(new Set<string>());
const newManualHost = reactive({
  name: '',
  address: '',
  target: 1000100,
  credential: '',
});

const loadedStorage = safeParseStorage(localStorage.getItem(STORAGE_KEY));
manualHosts.value = loadedStorage.manualHosts;
for (const key of loadedStorage.hiddenHostKeys) {
  hiddenHostKeySet.add(key);
}

watch(
  [manualHosts, () => Array.from(hiddenHostKeySet)],
  () => {
    // 主机管理属于 GUI 级状态，先落本地持久化，后续再替换为统一配置存储
    const payload: HostStorageData = {
      manualHosts: manualHosts.value,
      hiddenHostKeys: Array.from(hiddenHostKeySet),
    };
    localStorage.setItem(STORAGE_KEY, JSON.stringify(payload));
  },
  { deep: true },
);

const hiddenHostKeys = computed(() => Array.from(hiddenHostKeySet));

const discoveredHosts = computed(() =>
  discovery.hosts.value.filter((host) => !hiddenHostKeySet.has(discoveryHostKey(host))),
);

const hiddenDiscoveredHosts = computed(() =>
  discovery.hosts.value.filter((host) => hiddenHostKeySet.has(discoveryHostKey(host))),
);

const hostView = computed<HostViewItem[]>(() => {
  const manualByAddress = new Map<string, ManualHostItem>();
  for (const manual of manualHosts.value) {
    manualByAddress.set(manual.address, manual);
  }

  const rows: HostViewItem[] = [];
  const consumedManualIds = new Set<string>();

  for (const host of discoveredHosts.value) {
    const manual = manualByAddress.get(host.hostAddr);
    const merged = Boolean(manual);
    if (manual) {
      consumedManualIds.add(manual.id);
    }
    rows.push({
      id: `d:${discoveryHostKey(host)}`,
      manualId: manual?.id ?? null,
      source: merged ? 'manual+discovered' : 'discovered',
      name: manual?.name || host.hostName || host.hostAddr,
      address: host.hostAddr,
      ps5: host.ps5,
      discovered: true,
      stateText: host.stateText || String(host.state),
      hostId: host.hostId,
      target: host.target,
      runningAppName: host.runningAppName,
      credential: manual?.credential || '',
    });
  }

  for (const manual of manualHosts.value) {
    if (consumedManualIds.has(manual.id)) {
      continue;
    }
    // 未被发现命中的手动主机，保留为纯 manual 行
    rows.push({
      id: `m:${manual.id}`,
      manualId: manual.id,
      source: 'manual',
      name: manual.name || manual.address,
      address: manual.address,
      ps5: manual.target >= 1000000,
      discovered: false,
      stateText: 'manual',
      hostId: '',
      target: manual.target,
      runningAppName: '',
      credential: manual.credential,
    });
  }

  rows.sort((a, b) => a.name.localeCompare(b.name));
  return rows;
});

function addManualHost() {
  if (!newManualHost.address.trim()) {
    status.value = '新增失败: address 不能为空';
    return;
  }
  const host: ManualHostItem = {
    id: `${Date.now()}-${Math.random().toString(16).slice(2, 8)}`,
    name: newManualHost.name.trim(),
    address: newManualHost.address.trim(),
    target: newManualHost.target,
    credential: newManualHost.credential.trim(),
    createdAt: Date.now(),
  };
  manualHosts.value = [host, ...manualHosts.value];
  newManualHost.name = '';
  newManualHost.address = '';
  newManualHost.credential = '';
  status.value = `已新增手动主机: ${host.address}`;
}

function removeManualHost(id: string) {
  const before = manualHosts.value.length;
  manualHosts.value = manualHosts.value.filter((item) => item.id !== id);
  if (manualHosts.value.length === before) {
    status.value = '删除失败: 未找到手动主机';
    return;
  }
  status.value = '已删除手动主机';
}

function hideDiscoveredHost(host: ChiakiDiscoveryHostSnapshot) {
  hiddenHostKeySet.add(discoveryHostKey(host));
  status.value = `已隐藏主机: ${host.hostName || host.hostAddr}`;
}

function unhideDiscoveredHost(key: string) {
  hiddenHostKeySet.delete(key);
  status.value = '已取消隐藏';
}

async function wakeupHost(row: HostViewItem) {
  if (!row.discovered) {
    status.value = '手动主机暂不支持直接唤醒（缺少发现会话上下文）';
    return;
  }
  const host = discoveredHosts.value.find((item) => item.hostAddr === row.address);
  if (!host) {
    status.value = '唤醒失败: 主机不在当前发现列表';
    return;
  }
  try {
    // wakeup 依赖 discovery service 句柄，因此这里只支持 discovered 行
    const code = await discovery.wakeup(host, row.credential);
    const message = await window.chiakiApi.core.errorString(code);
    status.value = `wakeup(${row.address}) => code=${code}, message=${message}`;
  } catch (error) {
    status.value = `唤醒失败: ${normalizeError(error)}`;
  }
}

export function useHostManagement() {
  return {
    discovery,
    status,
    newManualHost,
    manualHosts,
    discoveredHosts,
    hiddenDiscoveredHosts,
    hiddenHostKeys,
    hostView,
    addManualHost,
    removeManualHost,
    hideDiscoveredHost,
    unhideDiscoveredHost,
    wakeupHost,
    discoveryHostKey,
  };
}

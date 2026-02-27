<script setup lang="ts">
import { useHostManagement } from '../modules/hosts/use-host-management';

const {
  discovery,
  status,
  newManualHost,
  hostView,
  hiddenDiscoveredHosts,
  addManualHost,
  removeManualHost,
  hideDiscoveredHost,
  unhideDiscoveredHost,
  wakeupHost,
  discoveryHostKey,
} = useHostManagement();

function hostSourceText(source: string): string {
  switch (source) {
    case 'manual+discovered':
      return '手动+发现';
    case 'discovered':
      return '发现';
    default:
      return '手动';
  }
}

function toggleDiscovery() {
  if (discovery.state.running) {
    void discovery.stop();
    return;
  }
  void discovery.start();
}

function hideHostByAddress(address: string) {
  const host = discovery.hosts.value.find((item) => item.hostAddr === address);
  if (!host) {
    status.value = `隐藏失败: 未找到地址 ${address}`;
    return;
  }
  hideDiscoveredHost(host);
}
</script>

<template>
  <section class="panel">
    <header class="panel-title">主机管理</header>
    <p class="panel-desc">阶段 2：迁移 Qt 主机列表模型（手动/发现/隐藏）并统一管理。</p>

    <div class="row">
      <button type="button" @click="toggleDiscovery">
        {{ discovery.state.running ? '停止发现服务' : '启动发现服务' }}
      </button>
      <button type="button" :disabled="!discovery.state.running" @click="discovery.pollOnce">
        刷新发现结果
      </button>
      <span class="chip">发现状态: {{ discovery.state.status }}</span>
    </div>

    <h3 class="sub-title">新增手动主机</h3>
    <div class="grid">
      <label class="field">
        <span>名称</span>
        <input v-model="newManualHost.name" type="text" placeholder="可选，如 PS5 客厅" />
      </label>
      <label class="field">
        <span>地址</span>
        <input v-model="newManualHost.address" type="text" placeholder="192.168.1.100" />
      </label>
      <label class="field">
        <span>Target</span>
        <select v-model.number="newManualHost.target">
          <option :value="800">PS4_8</option>
          <option :value="900">PS4_9</option>
          <option :value="1000">PS4_10</option>
          <option :value="1000100">PS5_1</option>
        </select>
      </label>
      <label class="field">
        <span>Wakeup Credential</span>
        <input
          v-model="newManualHost.credential"
          type="text"
          placeholder="十进制 uint64（可选）"
        />
      </label>
    </div>
    <div class="row">
      <button type="button" @click="addManualHost">新增手动主机</button>
    </div>

    <h3 class="sub-title">主机总览</h3>
    <div class="table-wrap">
      <table>
        <thead>
          <tr>
            <th>名称</th>
            <th>地址</th>
            <th>来源</th>
            <th>状态</th>
            <th>应用</th>
            <th>动作</th>
          </tr>
        </thead>
        <tbody>
          <tr v-for="row in hostView" :key="row.id">
            <td>{{ row.name }}</td>
            <td>{{ row.address }}</td>
            <td>{{ hostSourceText(row.source) }}</td>
            <td>{{ row.stateText }}</td>
            <td>{{ row.runningAppName || '-' }}</td>
            <td class="row-actions">
              <button type="button" :disabled="!row.discovered" @click="wakeupHost(row)">唤醒</button>
              <button
                v-if="row.source !== 'manual'"
                type="button"
                @click="hideHostByAddress(row.address)"
              >
                隐藏
              </button>
              <button
                v-if="row.source !== 'discovered'"
                type="button"
                :disabled="!row.manualId"
                @click="row.manualId && removeManualHost(row.manualId)"
              >
                删除手动
              </button>
            </td>
          </tr>
          <tr v-if="hostView.length === 0">
            <td colspan="6" class="empty-cell">暂无主机，请先新增手动主机或启动发现服务。</td>
          </tr>
        </tbody>
      </table>
    </div>

    <h3 class="sub-title">隐藏主机</h3>
    <div class="table-wrap">
      <table>
        <thead>
          <tr>
            <th>主机</th>
            <th>地址</th>
            <th>状态</th>
            <th>动作</th>
          </tr>
        </thead>
        <tbody>
          <tr v-for="host in hiddenDiscoveredHosts" :key="discoveryHostKey(host)">
            <td>{{ host.hostName || '-' }}</td>
            <td>{{ host.hostAddr }}</td>
            <td>{{ host.stateText || host.state }}</td>
            <td>
              <button type="button" @click="unhideDiscoveredHost(discoveryHostKey(host))">
                取消隐藏
              </button>
            </td>
          </tr>
          <tr v-if="hiddenDiscoveredHosts.length === 0">
            <td colspan="4" class="empty-cell">当前没有隐藏主机。</td>
          </tr>
        </tbody>
      </table>
    </div>

    <p class="status">{{ status }}</p>
  </section>
</template>

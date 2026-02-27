import { reactive, ref, watch } from 'vue';

export interface GuiPollingSettings {
  discoveryMs: number;
  registMs: number;
  sessionMs: number;
}

export interface GuiSessionVideoProfileSettings {
  width: number;
  height: number;
  maxFps: number;
  bitrate: number;
  codec: number;
}

export interface GuiSessionDefaultsSettings {
  autoRegist: boolean;
  audioVideoDisabled: number;
  packetLossMax: number;
  videoProfileAutoDowngrade: boolean;
  enableKeyboard: boolean;
  enableDualsense: boolean;
  videoProfile: GuiSessionVideoProfileSettings;
}

export interface GuiSettingsValues {
  polling: GuiPollingSettings;
  sessionDefaults: GuiSessionDefaultsSettings;
}

const STORAGE_KEY = 'chiaki.gui.settings.v1';

const DEFAULT_SETTINGS: GuiSettingsValues = {
  polling: {
    discoveryMs: 1000,
    registMs: 800,
    sessionMs: 500,
  },
  sessionDefaults: {
    autoRegist: false,
    audioVideoDisabled: 0,
    packetLossMax: 0,
    videoProfileAutoDowngrade: true,
    enableKeyboard: true,
    enableDualsense: true,
    videoProfile: {
      width: 1280,
      height: 720,
      maxFps: 60,
      bitrate: 10000,
      codec: 0,
    },
  },
};

function deepClone<T>(value: T): T {
  return JSON.parse(JSON.stringify(value)) as T;
}

function clampInt(value: number, min: number, max: number) {
  return Math.max(min, Math.min(max, Math.floor(value)));
}

function clampFloat(value: number, min: number, max: number) {
  return Math.max(min, Math.min(max, value));
}

function normalizeSettings(raw: Partial<GuiSettingsValues> | null | undefined): GuiSettingsValues {
  const merged = deepClone(DEFAULT_SETTINGS);
  if (!raw) {
    return merged;
  }

  if (raw.polling) {
    if (typeof raw.polling.discoveryMs === 'number') {
      merged.polling.discoveryMs = clampInt(raw.polling.discoveryMs, 200, 10000);
    }
    if (typeof raw.polling.registMs === 'number') {
      merged.polling.registMs = clampInt(raw.polling.registMs, 200, 10000);
    }
    if (typeof raw.polling.sessionMs === 'number') {
      merged.polling.sessionMs = clampInt(raw.polling.sessionMs, 200, 10000);
    }
  }

  if (raw.sessionDefaults) {
    if (typeof raw.sessionDefaults.autoRegist === 'boolean') {
      merged.sessionDefaults.autoRegist = raw.sessionDefaults.autoRegist;
    }
    if (typeof raw.sessionDefaults.audioVideoDisabled === 'number') {
      merged.sessionDefaults.audioVideoDisabled = clampInt(raw.sessionDefaults.audioVideoDisabled, 0, 3);
    }
    if (typeof raw.sessionDefaults.packetLossMax === 'number') {
      merged.sessionDefaults.packetLossMax = clampFloat(raw.sessionDefaults.packetLossMax, 0, 1);
    }
    if (typeof raw.sessionDefaults.videoProfileAutoDowngrade === 'boolean') {
      merged.sessionDefaults.videoProfileAutoDowngrade = raw.sessionDefaults.videoProfileAutoDowngrade;
    }
    if (typeof raw.sessionDefaults.enableKeyboard === 'boolean') {
      merged.sessionDefaults.enableKeyboard = raw.sessionDefaults.enableKeyboard;
    }
    if (typeof raw.sessionDefaults.enableDualsense === 'boolean') {
      merged.sessionDefaults.enableDualsense = raw.sessionDefaults.enableDualsense;
    }

    if (raw.sessionDefaults.videoProfile) {
      const vp = raw.sessionDefaults.videoProfile;
      if (typeof vp.width === 'number') {
        merged.sessionDefaults.videoProfile.width = clampInt(vp.width, 320, 7680);
      }
      if (typeof vp.height === 'number') {
        merged.sessionDefaults.videoProfile.height = clampInt(vp.height, 180, 4320);
      }
      if (typeof vp.maxFps === 'number') {
        merged.sessionDefaults.videoProfile.maxFps = clampInt(vp.maxFps, 1, 240);
      }
      if (typeof vp.bitrate === 'number') {
        merged.sessionDefaults.videoProfile.bitrate = clampInt(vp.bitrate, 500, 200000);
      }
      if (typeof vp.codec === 'number') {
        merged.sessionDefaults.videoProfile.codec = clampInt(vp.codec, 0, 10);
      }
    }
  }

  return merged;
}

function loadSettings(): GuiSettingsValues {
  const raw = localStorage.getItem(STORAGE_KEY);
  if (!raw) {
    return deepClone(DEFAULT_SETTINGS);
  }
  try {
    return normalizeSettings(JSON.parse(raw) as Partial<GuiSettingsValues>);
  } catch {
    return deepClone(DEFAULT_SETTINGS);
  }
}

const values = reactive<GuiSettingsValues>(loadSettings());
const status = ref('设置已加载');

watch(
  values,
  () => {
    // 设置在 GUI 侧做本地持久化，后续可迁移到统一配置层
    const normalized = normalizeSettings(values);
    values.polling.discoveryMs = normalized.polling.discoveryMs;
    values.polling.registMs = normalized.polling.registMs;
    values.polling.sessionMs = normalized.polling.sessionMs;
    values.sessionDefaults.autoRegist = normalized.sessionDefaults.autoRegist;
    values.sessionDefaults.audioVideoDisabled = normalized.sessionDefaults.audioVideoDisabled;
    values.sessionDefaults.packetLossMax = normalized.sessionDefaults.packetLossMax;
    values.sessionDefaults.videoProfileAutoDowngrade =
      normalized.sessionDefaults.videoProfileAutoDowngrade;
    values.sessionDefaults.enableKeyboard = normalized.sessionDefaults.enableKeyboard;
    values.sessionDefaults.enableDualsense = normalized.sessionDefaults.enableDualsense;
    values.sessionDefaults.videoProfile.width = normalized.sessionDefaults.videoProfile.width;
    values.sessionDefaults.videoProfile.height = normalized.sessionDefaults.videoProfile.height;
    values.sessionDefaults.videoProfile.maxFps = normalized.sessionDefaults.videoProfile.maxFps;
    values.sessionDefaults.videoProfile.bitrate = normalized.sessionDefaults.videoProfile.bitrate;
    values.sessionDefaults.videoProfile.codec = normalized.sessionDefaults.videoProfile.codec;

    localStorage.setItem(STORAGE_KEY, JSON.stringify(values));
  },
  { deep: true },
);

function resetToDefaults() {
  const defaults = deepClone(DEFAULT_SETTINGS);
  values.polling.discoveryMs = defaults.polling.discoveryMs;
  values.polling.registMs = defaults.polling.registMs;
  values.polling.sessionMs = defaults.polling.sessionMs;
  values.sessionDefaults.autoRegist = defaults.sessionDefaults.autoRegist;
  values.sessionDefaults.audioVideoDisabled = defaults.sessionDefaults.audioVideoDisabled;
  values.sessionDefaults.packetLossMax = defaults.sessionDefaults.packetLossMax;
  values.sessionDefaults.videoProfileAutoDowngrade = defaults.sessionDefaults.videoProfileAutoDowngrade;
  values.sessionDefaults.enableKeyboard = defaults.sessionDefaults.enableKeyboard;
  values.sessionDefaults.enableDualsense = defaults.sessionDefaults.enableDualsense;
  values.sessionDefaults.videoProfile.width = defaults.sessionDefaults.videoProfile.width;
  values.sessionDefaults.videoProfile.height = defaults.sessionDefaults.videoProfile.height;
  values.sessionDefaults.videoProfile.maxFps = defaults.sessionDefaults.videoProfile.maxFps;
  values.sessionDefaults.videoProfile.bitrate = defaults.sessionDefaults.videoProfile.bitrate;
  values.sessionDefaults.videoProfile.codec = defaults.sessionDefaults.videoProfile.codec;
  status.value = '已恢复默认设置';
}

function markSaved() {
  status.value = `已保存 (${new Date().toLocaleTimeString()})`;
}

export function useSettingsManagement() {
  return {
    values,
    status,
    resetToDefaults,
    markSaved,
  };
}

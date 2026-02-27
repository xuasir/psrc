#include <node_api.h>

#include <chiaki/common.h>
#include <chiaki/controller.h>
#include <chiaki/discovery.h>
#include <chiaki/discoveryservice.h>
#include <chiaki/log.h>
#include <chiaki/orientation.h>
#include <chiaki/regist.h>
#include <chiaki/remote/holepunch.h>
#include <chiaki/session.h>
#include <chiaki/time.h>

#include <array>
#include <atomic>
#include <cctype>
#include <cstdint>
#include <cstring>
#include <memory>
#include <mutex>
#include <string>
#include <unordered_map>
#include <utility>
#include <vector>

#ifdef _WIN32
#include <winsock2.h>
#include <ws2tcpip.h>
#else
#include <arpa/inet.h>
#include <netinet/in.h>
#endif

namespace {

// -----------------------------
// N-API 工具函数
// -----------------------------

napi_value MakeUndefined(napi_env env) {
  napi_value v;
  napi_get_undefined(env, &v);
  return v;
}

napi_value MakeNull(napi_env env) {
  napi_value v;
  napi_get_null(env, &v);
  return v;
}

void ThrowTypeError(napi_env env, const char *message) {
  napi_throw_type_error(env, nullptr, message);
}

void ThrowError(napi_env env, const char *message) {
  napi_throw_error(env, nullptr, message);
}

void ThrowError(napi_env env, const std::string &message) {
  napi_throw_error(env, nullptr, message.c_str());
}

bool EnsureArgsCount(napi_env env, size_t argc, size_t expected, const char *usage) {
  if (argc != expected) {
    ThrowTypeError(env, usage);
    return false;
  }
  return true;
}

bool GetInt32(napi_env env, napi_value value, int32_t *out) {
  return napi_get_value_int32(env, value, out) == napi_ok;
}

bool GetUint32(napi_env env, napi_value value, uint32_t *out) {
  return napi_get_value_uint32(env, value, out) == napi_ok;
}

bool GetBool(napi_env env, napi_value value, bool *out) {
  return napi_get_value_bool(env, value, out) == napi_ok;
}

bool GetDouble(napi_env env, napi_value value, double *out) {
  return napi_get_value_double(env, value, out) == napi_ok;
}

bool GetUint64(napi_env env, napi_value value, uint64_t *out) {
  bool lossless = false;
  if (napi_get_value_bigint_uint64(env, value, out, &lossless) == napi_ok && lossless) {
    return true;
  }

  double d = 0;
  if (napi_get_value_double(env, value, &d) == napi_ok && d >= 0) {
    *out = static_cast<uint64_t>(d);
    return true;
  }
  return false;
}

std::string GetString(napi_env env, napi_value value, bool *ok_out) {
  *ok_out = false;
  napi_valuetype type;
  if (napi_typeof(env, value, &type) != napi_ok || type != napi_string) {
    return {};
  }

  size_t len = 0;
  if (napi_get_value_string_utf8(env, value, nullptr, 0, &len) != napi_ok) {
    return {};
  }

  std::string s(len, '\0');
  size_t written = 0;
  if (napi_get_value_string_utf8(env, value, s.data(), len + 1, &written) != napi_ok) {
    return {};
  }
  s.resize(written);
  *ok_out = true;
  return s;
}

napi_value MakeString(napi_env env, const std::string &s) {
  napi_value out;
  napi_create_string_utf8(env, s.c_str(), s.size(), &out);
  return out;
}

napi_value MakeStringOrNull(napi_env env, const char *s) {
  if (!s) {
    return MakeNull(env);
  }
  napi_value out;
  napi_create_string_utf8(env, s, NAPI_AUTO_LENGTH, &out);
  return out;
}

napi_value MakeInt32(napi_env env, int32_t v) {
  napi_value out;
  napi_create_int32(env, v, &out);
  return out;
}

napi_value MakeUint32(napi_env env, uint32_t v) {
  napi_value out;
  napi_create_uint32(env, v, &out);
  return out;
}

napi_value MakeBool(napi_env env, bool v) {
  napi_value out;
  napi_get_boolean(env, v, &out);
  return out;
}

napi_value MakeDouble(napi_env env, double v) {
  napi_value out;
  napi_create_double(env, v, &out);
  return out;
}

napi_value MakeUint64(napi_env env, uint64_t v) {
  napi_value out;
  napi_create_bigint_uint64(env, v, &out);
  return out;
}

bool HasNamedProperty(napi_env env, napi_value obj, const char *name) {
  bool has = false;
  napi_has_named_property(env, obj, name, &has);
  return has;
}

bool GetNamedProperty(napi_env env, napi_value obj, const char *name, napi_value *out) {
  if (!HasNamedProperty(env, obj, name)) {
    return false;
  }
  return napi_get_named_property(env, obj, name, out) == napi_ok;
}

void SetNamedProperty(napi_env env, napi_value obj, const char *name, napi_value value) {
  napi_set_named_property(env, obj, name, value);
}

bool HexToBytes(const std::string &hex, std::vector<uint8_t> *out) {
  if (hex.size() % 2 != 0) {
    return false;
  }
  out->clear();
  out->reserve(hex.size() / 2);

  auto hex_val = [](char c) -> int {
    if (c >= '0' && c <= '9') return c - '0';
    if (c >= 'a' && c <= 'f') return c - 'a' + 10;
    if (c >= 'A' && c <= 'F') return c - 'A' + 10;
    return -1;
  };

  for (size_t i = 0; i < hex.size(); i += 2) {
    int hi = hex_val(hex[i]);
    int lo = hex_val(hex[i + 1]);
    if (hi < 0 || lo < 0) {
      return false;
    }
    out->push_back(static_cast<uint8_t>((hi << 4) | lo));
  }
  return true;
}

std::string BytesToHex(const uint8_t *data, size_t size) {
  static constexpr char kHex[] = "0123456789abcdef";
  std::string out;
  out.resize(size * 2);
  for (size_t i = 0; i < size; ++i) {
    out[i * 2] = kHex[(data[i] >> 4) & 0xF];
    out[i * 2 + 1] = kHex[data[i] & 0xF];
  }
  return out;
}

bool ValueToBytes(napi_env env, napi_value value, std::vector<uint8_t> *out) {
  bool is_buffer = false;
  if (napi_is_buffer(env, value, &is_buffer) == napi_ok && is_buffer) {
    void *buf = nullptr;
    size_t len = 0;
    if (napi_get_buffer_info(env, value, &buf, &len) != napi_ok) {
      return false;
    }
    const uint8_t *bytes = static_cast<const uint8_t *>(buf);
    out->assign(bytes, bytes + len);
    return true;
  }

  bool ok = false;
  std::string s = GetString(env, value, &ok);
  if (!ok) {
    return false;
  }
  return HexToBytes(s, out);
}

bool GetOptionalBool(napi_env env, napi_value obj, const char *name, bool default_value) {
  napi_value prop;
  if (!GetNamedProperty(env, obj, name, &prop)) {
    return default_value;
  }
  bool v = default_value;
  if (!GetBool(env, prop, &v)) {
    return default_value;
  }
  return v;
}

int32_t GetOptionalInt32(napi_env env, napi_value obj, const char *name, int32_t default_value) {
  napi_value prop;
  if (!GetNamedProperty(env, obj, name, &prop)) {
    return default_value;
  }
  int32_t v = default_value;
  if (!GetInt32(env, prop, &v)) {
    return default_value;
  }
  return v;
}

uint32_t GetOptionalUint32(napi_env env, napi_value obj, const char *name, uint32_t default_value) {
  napi_value prop;
  if (!GetNamedProperty(env, obj, name, &prop)) {
    return default_value;
  }
  uint32_t v = default_value;
  if (!GetUint32(env, prop, &v)) {
    return default_value;
  }
  return v;
}

double GetOptionalDouble(napi_env env, napi_value obj, const char *name, double default_value) {
  napi_value prop;
  if (!GetNamedProperty(env, obj, name, &prop)) {
    return default_value;
  }
  double v = default_value;
  if (!GetDouble(env, prop, &v)) {
    return default_value;
  }
  return v;
}

// -----------------------------
// 全局状态
// -----------------------------

std::atomic<int32_t> g_next_id{1};

int32_t NextId() {
  return g_next_id.fetch_add(1);
}

struct LogEntry {
  uint32_t level = 0;
  std::string message;
};

struct LogHandle {
  ChiakiLog log{};
  std::mutex mutex;
  std::vector<LogEntry> entries;
};

std::mutex g_log_mutex;
std::unordered_map<int32_t, std::unique_ptr<LogHandle>> g_logs;
LogHandle g_default_log;
bool g_default_log_initialized = false;

void DefaultLogInitIfNeeded() {
  if (g_default_log_initialized) {
    return;
  }
  chiaki_log_init(&g_default_log.log, CHIAKI_LOG_ALL, chiaki_log_cb_print, nullptr);
  g_default_log_initialized = true;
}

void LogCaptureCb(ChiakiLogLevel level, const char *msg, void *user) {
  auto *handle = static_cast<LogHandle *>(user);
  if (!handle) {
    return;
  }

  std::lock_guard<std::mutex> lock(handle->mutex);
  handle->entries.push_back({static_cast<uint32_t>(level), msg ? msg : ""});
}

ChiakiLog *ResolveLog(int32_t log_id) {
  if (log_id <= 0) {
    DefaultLogInitIfNeeded();
    return &g_default_log.log;
  }

  std::lock_guard<std::mutex> lock(g_log_mutex);
  auto it = g_logs.find(log_id);
  if (it == g_logs.end()) {
    return nullptr;
  }
  return &it->second->log;
}

struct DiscoveryHostSnapshot {
  bool ps5 = false;
  ChiakiDiscoveryHostState state = CHIAKI_DISCOVERY_HOST_STATE_UNKNOWN;
  ChiakiTarget target = CHIAKI_TARGET_PS4_UNKNOWN;
  uint16_t host_request_port = 0;
  std::string host_addr;
  std::string system_version;
  std::string device_discovery_protocol_version;
  std::string host_name;
  std::string host_type;
  std::string host_id;
  std::string running_app_titleid;
  std::string running_app_name;
};

struct DiscoveryServiceHandle {
  ChiakiDiscoveryService service{};
  bool initialized = false;
  std::string send_host;

  std::mutex mutex;
  uint64_t generation = 0;
  std::vector<DiscoveryHostSnapshot> hosts;
};

std::mutex g_discovery_mutex;
std::unordered_map<int32_t, std::unique_ptr<DiscoveryServiceHandle>> g_discovery_services;

void DiscoveryServiceCb(ChiakiDiscoveryHost *hosts, size_t hosts_count, void *user) {
  auto *handle = static_cast<DiscoveryServiceHandle *>(user);
  if (!handle) {
    return;
  }

  std::vector<DiscoveryHostSnapshot> snapshots;
  snapshots.reserve(hosts_count);

  for (size_t i = 0; i < hosts_count; ++i) {
    ChiakiDiscoveryHost *h = &hosts[i];
    DiscoveryHostSnapshot s;
    s.ps5 = chiaki_discovery_host_is_ps5(h);
    s.state = h->state;
    s.target = chiaki_discovery_host_system_version_target(h);
    s.host_request_port = h->host_request_port;
    s.host_addr = h->host_addr ? h->host_addr : "";
    s.system_version = h->system_version ? h->system_version : "";
    s.device_discovery_protocol_version = h->device_discovery_protocol_version ? h->device_discovery_protocol_version : "";
    s.host_name = h->host_name ? h->host_name : "";
    s.host_type = h->host_type ? h->host_type : "";
    s.host_id = h->host_id ? h->host_id : "";
    s.running_app_titleid = h->running_app_titleid ? h->running_app_titleid : "";
    s.running_app_name = h->running_app_name ? h->running_app_name : "";
    snapshots.push_back(std::move(s));
  }

  std::lock_guard<std::mutex> lock(handle->mutex);
  handle->hosts.swap(snapshots);
  handle->generation++;
}

DiscoveryServiceHandle *GetDiscoveryService(int32_t id) {
  std::lock_guard<std::mutex> lock(g_discovery_mutex);
  auto it = g_discovery_services.find(id);
  if (it == g_discovery_services.end()) {
    return nullptr;
  }
  return it->second.get();
}

struct HolepunchHandle {
  ChiakiHolepunchSession session = nullptr;
};

std::mutex g_holepunch_mutex;
std::unordered_map<int32_t, std::unique_ptr<HolepunchHandle>> g_holepunch_sessions;

HolepunchHandle *GetHolepunchHandle(int32_t id) {
  std::lock_guard<std::mutex> lock(g_holepunch_mutex);
  auto it = g_holepunch_sessions.find(id);
  if (it == g_holepunch_sessions.end()) {
    return nullptr;
  }
  return it->second.get();
}

struct ControllerHandle {
  ChiakiControllerState state{};
};

std::mutex g_controller_mutex;
std::unordered_map<int32_t, std::unique_ptr<ControllerHandle>> g_controllers;

ControllerHandle *GetController(int32_t id) {
  std::lock_guard<std::mutex> lock(g_controller_mutex);
  auto it = g_controllers.find(id);
  if (it == g_controllers.end()) {
    return nullptr;
  }
  return it->second.get();
}

struct OrientationTrackerHandle {
  ChiakiOrientationTracker tracker{};
};

struct AccelZeroHandle {
  ChiakiAccelNewZero accel{};
};

std::mutex g_orientation_mutex;
std::unordered_map<int32_t, std::unique_ptr<OrientationTrackerHandle>> g_trackers;
std::unordered_map<int32_t, std::unique_ptr<AccelZeroHandle>> g_accel_zeros;

OrientationTrackerHandle *GetTracker(int32_t id) {
  std::lock_guard<std::mutex> lock(g_orientation_mutex);
  auto it = g_trackers.find(id);
  if (it == g_trackers.end()) {
    return nullptr;
  }
  return it->second.get();
}

AccelZeroHandle *GetAccelZero(int32_t id) {
  std::lock_guard<std::mutex> lock(g_orientation_mutex);
  auto it = g_accel_zeros.find(id);
  if (it == g_accel_zeros.end()) {
    return nullptr;
  }
  return it->second.get();
}

struct RegistEventSnapshot {
  ChiakiRegistEventType type = CHIAKI_REGIST_EVENT_TYPE_FINISHED_FAILED;
  bool has_host = false;
  ChiakiRegisteredHost host{};
};

struct RegistHandle {
  ChiakiRegist regist{};
  bool started = false;

  ChiakiRegistInfo info{};
  std::string host;
  std::string psn_online_id;
  std::array<uint8_t, CHIAKI_PSN_ACCOUNT_ID_SIZE> psn_account_id{};

  std::mutex events_mutex;
  std::vector<RegistEventSnapshot> events;

  int32_t log_id = 0;
};

std::mutex g_regist_mutex;
std::unordered_map<int32_t, std::unique_ptr<RegistHandle>> g_regists;

RegistHandle *GetRegist(int32_t id) {
  std::lock_guard<std::mutex> lock(g_regist_mutex);
  auto it = g_regists.find(id);
  if (it == g_regists.end()) {
    return nullptr;
  }
  return it->second.get();
}

void RegistCb(ChiakiRegistEvent *event, void *user) {
  auto *handle = static_cast<RegistHandle *>(user);
  if (!handle || !event) {
    return;
  }

  RegistEventSnapshot snapshot;
  snapshot.type = event->type;
  if (event->registered_host) {
    snapshot.has_host = true;
    snapshot.host = *event->registered_host;
  }

  std::lock_guard<std::mutex> lock(handle->events_mutex);
  handle->events.push_back(snapshot);
}

struct SessionEventSnapshot {
  ChiakiEventType type = CHIAKI_EVENT_CONNECTED;
  ChiakiQuitReason quit_reason = CHIAKI_QUIT_REASON_NONE;
  std::string quit_reason_str;
  bool pin_incorrect = false;
  bool holepunch_finished = false;
  std::string keyboard_text;
  uint8_t rumble_unknown = 0;
  uint8_t rumble_left = 0;
  uint8_t rumble_right = 0;
  uint8_t trigger_type_left = 0;
  uint8_t trigger_type_right = 0;
  std::array<uint8_t, 10> trigger_left{};
  std::array<uint8_t, 10> trigger_right{};
  std::array<uint8_t, 3> led_state{};
  uint8_t player_index = 0;
  ChiakiDualSenseEffectIntensity intensity = Off;
  std::string server_nickname;
  bool has_registered_host = false;
  ChiakiRegisteredHost registered_host{};
};

struct SessionHandle {
  ChiakiSession session{};
  ChiakiConnectInfo connect_info{};
  bool initialized = false;

  std::string host;
  std::array<char, CHIAKI_SESSION_AUTH_SIZE> regist_key{};
  std::array<uint8_t, 0x10> morning{};
  std::array<uint8_t, CHIAKI_PSN_ACCOUNT_ID_SIZE> psn_account_id{};

  std::mutex events_mutex;
  std::vector<SessionEventSnapshot> events;
};

std::mutex g_session_mutex;
std::unordered_map<int32_t, std::unique_ptr<SessionHandle>> g_sessions;

SessionHandle *GetSession(int32_t id) {
  std::lock_guard<std::mutex> lock(g_session_mutex);
  auto it = g_sessions.find(id);
  if (it == g_sessions.end()) {
    return nullptr;
  }
  return it->second.get();
}

void SessionEventCb(ChiakiEvent *event, void *user) {
  auto *handle = static_cast<SessionHandle *>(user);
  if (!handle || !event) {
    return;
  }

  SessionEventSnapshot snapshot;
  snapshot.type = event->type;

  switch (event->type) {
    case CHIAKI_EVENT_QUIT:
      snapshot.quit_reason = event->quit.reason;
      snapshot.quit_reason_str = event->quit.reason_str ? event->quit.reason_str : "";
      break;
    case CHIAKI_EVENT_LOGIN_PIN_REQUEST:
      snapshot.pin_incorrect = event->login_pin_request.pin_incorrect;
      break;
    case CHIAKI_EVENT_HOLEPUNCH:
      snapshot.holepunch_finished = event->data_holepunch.finished;
      break;
    case CHIAKI_EVENT_KEYBOARD_TEXT_CHANGE:
      snapshot.keyboard_text = event->keyboard.text_str ? event->keyboard.text_str : "";
      break;
    case CHIAKI_EVENT_NICKNAME_RECEIVED:
      snapshot.server_nickname = event->server_nickname;
      break;
    case CHIAKI_EVENT_RUMBLE:
      snapshot.rumble_unknown = event->rumble.unknown;
      snapshot.rumble_left = event->rumble.left;
      snapshot.rumble_right = event->rumble.right;
      break;
    case CHIAKI_EVENT_TRIGGER_EFFECTS:
      snapshot.trigger_type_left = event->trigger_effects.type_left;
      snapshot.trigger_type_right = event->trigger_effects.type_right;
      std::memcpy(snapshot.trigger_left.data(), event->trigger_effects.left, snapshot.trigger_left.size());
      std::memcpy(snapshot.trigger_right.data(), event->trigger_effects.right, snapshot.trigger_right.size());
      break;
    case CHIAKI_EVENT_LED_COLOR:
      std::memcpy(snapshot.led_state.data(), event->led_state, snapshot.led_state.size());
      break;
    case CHIAKI_EVENT_PLAYER_INDEX:
      snapshot.player_index = event->player_index;
      break;
    case CHIAKI_EVENT_REGIST:
      snapshot.has_registered_host = true;
      snapshot.registered_host = event->host;
      break;
    case CHIAKI_EVENT_HAPTIC_INTENSITY:
    case CHIAKI_EVENT_TRIGGER_INTENSITY:
      snapshot.intensity = event->intensity;
      break;
    default:
      break;
  }

  std::lock_guard<std::mutex> lock(handle->events_mutex);
  handle->events.push_back(std::move(snapshot));
}

napi_value ControllerStateToJs(napi_env env, const ChiakiControllerState &state) {
  napi_value obj;
  napi_create_object(env, &obj);

  SetNamedProperty(env, obj, "buttons", MakeUint32(env, state.buttons));
  SetNamedProperty(env, obj, "l2State", MakeUint32(env, state.l2_state));
  SetNamedProperty(env, obj, "r2State", MakeUint32(env, state.r2_state));
  SetNamedProperty(env, obj, "leftX", MakeInt32(env, state.left_x));
  SetNamedProperty(env, obj, "leftY", MakeInt32(env, state.left_y));
  SetNamedProperty(env, obj, "rightX", MakeInt32(env, state.right_x));
  SetNamedProperty(env, obj, "rightY", MakeInt32(env, state.right_y));

  SetNamedProperty(env, obj, "gyroX", MakeDouble(env, state.gyro_x));
  SetNamedProperty(env, obj, "gyroY", MakeDouble(env, state.gyro_y));
  SetNamedProperty(env, obj, "gyroZ", MakeDouble(env, state.gyro_z));
  SetNamedProperty(env, obj, "accelX", MakeDouble(env, state.accel_x));
  SetNamedProperty(env, obj, "accelY", MakeDouble(env, state.accel_y));
  SetNamedProperty(env, obj, "accelZ", MakeDouble(env, state.accel_z));
  SetNamedProperty(env, obj, "orientX", MakeDouble(env, state.orient_x));
  SetNamedProperty(env, obj, "orientY", MakeDouble(env, state.orient_y));
  SetNamedProperty(env, obj, "orientZ", MakeDouble(env, state.orient_z));
  SetNamedProperty(env, obj, "orientW", MakeDouble(env, state.orient_w));

  napi_value touches;
  napi_create_array_with_length(env, CHIAKI_CONTROLLER_TOUCHES_MAX, &touches);
  for (size_t i = 0; i < CHIAKI_CONTROLLER_TOUCHES_MAX; ++i) {
    napi_value touch;
    napi_create_object(env, &touch);
    SetNamedProperty(env, touch, "id", MakeInt32(env, state.touches[i].id));
    SetNamedProperty(env, touch, "x", MakeUint32(env, state.touches[i].x));
    SetNamedProperty(env, touch, "y", MakeUint32(env, state.touches[i].y));
    napi_set_element(env, touches, i, touch);
  }
  SetNamedProperty(env, obj, "touches", touches);

  return obj;
}

void ApplyControllerPatchFromJs(napi_env env, napi_value patch, ChiakiControllerState *state) {
  if (!patch || !state) {
    return;
  }

  napi_value value;
  uint32_t u32 = 0;
  int32_t i32 = 0;
  double d = 0;

  if (GetNamedProperty(env, patch, "buttons", &value) && GetUint32(env, value, &u32)) state->buttons = u32;
  if (GetNamedProperty(env, patch, "l2State", &value) && GetUint32(env, value, &u32)) state->l2_state = static_cast<uint8_t>(u32);
  if (GetNamedProperty(env, patch, "r2State", &value) && GetUint32(env, value, &u32)) state->r2_state = static_cast<uint8_t>(u32);

  if (GetNamedProperty(env, patch, "leftX", &value) && GetInt32(env, value, &i32)) state->left_x = static_cast<int16_t>(i32);
  if (GetNamedProperty(env, patch, "leftY", &value) && GetInt32(env, value, &i32)) state->left_y = static_cast<int16_t>(i32);
  if (GetNamedProperty(env, patch, "rightX", &value) && GetInt32(env, value, &i32)) state->right_x = static_cast<int16_t>(i32);
  if (GetNamedProperty(env, patch, "rightY", &value) && GetInt32(env, value, &i32)) state->right_y = static_cast<int16_t>(i32);

  if (GetNamedProperty(env, patch, "gyroX", &value) && GetDouble(env, value, &d)) state->gyro_x = static_cast<float>(d);
  if (GetNamedProperty(env, patch, "gyroY", &value) && GetDouble(env, value, &d)) state->gyro_y = static_cast<float>(d);
  if (GetNamedProperty(env, patch, "gyroZ", &value) && GetDouble(env, value, &d)) state->gyro_z = static_cast<float>(d);
  if (GetNamedProperty(env, patch, "accelX", &value) && GetDouble(env, value, &d)) state->accel_x = static_cast<float>(d);
  if (GetNamedProperty(env, patch, "accelY", &value) && GetDouble(env, value, &d)) state->accel_y = static_cast<float>(d);
  if (GetNamedProperty(env, patch, "accelZ", &value) && GetDouble(env, value, &d)) state->accel_z = static_cast<float>(d);
  if (GetNamedProperty(env, patch, "orientX", &value) && GetDouble(env, value, &d)) state->orient_x = static_cast<float>(d);
  if (GetNamedProperty(env, patch, "orientY", &value) && GetDouble(env, value, &d)) state->orient_y = static_cast<float>(d);
  if (GetNamedProperty(env, patch, "orientZ", &value) && GetDouble(env, value, &d)) state->orient_z = static_cast<float>(d);
  if (GetNamedProperty(env, patch, "orientW", &value) && GetDouble(env, value, &d)) state->orient_w = static_cast<float>(d);
}

napi_value EventSnapshotToJs(napi_env env, const SessionEventSnapshot &ev) {
  napi_value obj;
  napi_create_object(env, &obj);

  SetNamedProperty(env, obj, "type", MakeInt32(env, static_cast<int32_t>(ev.type)));

  if (ev.type == CHIAKI_EVENT_QUIT) {
    SetNamedProperty(env, obj, "reason", MakeInt32(env, static_cast<int32_t>(ev.quit_reason)));
    SetNamedProperty(env, obj, "reasonStr", MakeString(env, ev.quit_reason_str));
  } else if (ev.type == CHIAKI_EVENT_LOGIN_PIN_REQUEST) {
    SetNamedProperty(env, obj, "pinIncorrect", MakeBool(env, ev.pin_incorrect));
  } else if (ev.type == CHIAKI_EVENT_HOLEPUNCH) {
    SetNamedProperty(env, obj, "finished", MakeBool(env, ev.holepunch_finished));
  } else if (ev.type == CHIAKI_EVENT_KEYBOARD_TEXT_CHANGE) {
    SetNamedProperty(env, obj, "text", MakeString(env, ev.keyboard_text));
  } else if (ev.type == CHIAKI_EVENT_NICKNAME_RECEIVED) {
    SetNamedProperty(env, obj, "serverNickname", MakeString(env, ev.server_nickname));
  } else if (ev.type == CHIAKI_EVENT_RUMBLE) {
    SetNamedProperty(env, obj, "unknown", MakeUint32(env, ev.rumble_unknown));
    SetNamedProperty(env, obj, "left", MakeUint32(env, ev.rumble_left));
    SetNamedProperty(env, obj, "right", MakeUint32(env, ev.rumble_right));
  } else if (ev.type == CHIAKI_EVENT_TRIGGER_EFFECTS) {
    SetNamedProperty(env, obj, "typeLeft", MakeUint32(env, ev.trigger_type_left));
    SetNamedProperty(env, obj, "typeRight", MakeUint32(env, ev.trigger_type_right));
    SetNamedProperty(env, obj, "leftHex", MakeString(env, BytesToHex(ev.trigger_left.data(), ev.trigger_left.size())));
    SetNamedProperty(env, obj, "rightHex", MakeString(env, BytesToHex(ev.trigger_right.data(), ev.trigger_right.size())));
  } else if (ev.type == CHIAKI_EVENT_LED_COLOR) {
    SetNamedProperty(env, obj, "ledHex", MakeString(env, BytesToHex(ev.led_state.data(), ev.led_state.size())));
  } else if (ev.type == CHIAKI_EVENT_PLAYER_INDEX) {
    SetNamedProperty(env, obj, "playerIndex", MakeUint32(env, ev.player_index));
  } else if (ev.type == CHIAKI_EVENT_REGIST && ev.has_registered_host) {
    napi_value host_obj;
    napi_create_object(env, &host_obj);
    SetNamedProperty(env, host_obj, "target", MakeInt32(env, static_cast<int32_t>(ev.registered_host.target)));
    SetNamedProperty(env, host_obj, "serverNickname", MakeString(env, ev.registered_host.server_nickname));
    SetNamedProperty(env, host_obj, "rpRegistKeyHex", MakeString(env, BytesToHex(reinterpret_cast<const uint8_t *>(ev.registered_host.rp_regist_key), CHIAKI_SESSION_AUTH_SIZE)));
    SetNamedProperty(env, host_obj, "rpKeyType", MakeUint32(env, ev.registered_host.rp_key_type));
    SetNamedProperty(env, host_obj, "rpKeyHex", MakeString(env, BytesToHex(ev.registered_host.rp_key, sizeof(ev.registered_host.rp_key))));
    SetNamedProperty(env, obj, "registeredHost", host_obj);
  } else if (ev.type == CHIAKI_EVENT_HAPTIC_INTENSITY || ev.type == CHIAKI_EVENT_TRIGGER_INTENSITY) {
    SetNamedProperty(env, obj, "intensity", MakeInt32(env, static_cast<int32_t>(ev.intensity)));
  }

  return obj;
}

// -----------------------------
// Core API
// -----------------------------

napi_value LibInitJs(napi_env env, napi_callback_info info) {
  (void)info;
  return MakeInt32(env, chiaki_lib_init());
}

napi_value ErrorStringJs(napi_env env, napi_callback_info info) {
  size_t argc = 1;
  napi_value argv[1];
  napi_get_cb_info(env, info, &argc, argv, nullptr, nullptr);
  if (!EnsureArgsCount(env, argc, 1, "errorString(code)")) return nullptr;

  int32_t code = 0;
  if (!GetInt32(env, argv[0], &code)) {
    ThrowTypeError(env, "code 必须是 int32");
    return nullptr;
  }

  return MakeStringOrNull(env, chiaki_error_string(static_cast<ChiakiErrorCode>(code)));
}

napi_value RpVersionStringJs(napi_env env, napi_callback_info info) {
  size_t argc = 1;
  napi_value argv[1];
  napi_get_cb_info(env, info, &argc, argv, nullptr, nullptr);
  if (!EnsureArgsCount(env, argc, 1, "rpVersionString(target)")) return nullptr;

  int32_t target = 0;
  if (!GetInt32(env, argv[0], &target)) {
    ThrowTypeError(env, "target 必须是 int32");
    return nullptr;
  }

  return MakeStringOrNull(env, chiaki_rp_version_string(static_cast<ChiakiTarget>(target)));
}

napi_value RpApplicationReasonStringJs(napi_env env, napi_callback_info info) {
  size_t argc = 1;
  napi_value argv[1];
  napi_get_cb_info(env, info, &argc, argv, nullptr, nullptr);
  if (!EnsureArgsCount(env, argc, 1, "rpApplicationReasonString(reason)")) return nullptr;

  uint32_t reason = 0;
  if (!GetUint32(env, argv[0], &reason)) {
    ThrowTypeError(env, "reason 必须是 uint32");
    return nullptr;
  }

  return MakeStringOrNull(env, chiaki_rp_application_reason_string(reason));
}

napi_value QuitReasonStringJs(napi_env env, napi_callback_info info) {
  size_t argc = 1;
  napi_value argv[1];
  napi_get_cb_info(env, info, &argc, argv, nullptr, nullptr);
  if (!EnsureArgsCount(env, argc, 1, "quitReasonString(reason)")) return nullptr;

  int32_t reason = 0;
  if (!GetInt32(env, argv[0], &reason)) {
    ThrowTypeError(env, "reason 必须是 int32");
    return nullptr;
  }

  return MakeStringOrNull(env, chiaki_quit_reason_string(static_cast<ChiakiQuitReason>(reason)));
}

napi_value QuitReasonIsErrorJs(napi_env env, napi_callback_info info) {
  size_t argc = 1;
  napi_value argv[1];
  napi_get_cb_info(env, info, &argc, argv, nullptr, nullptr);
  if (!EnsureArgsCount(env, argc, 1, "quitReasonIsError(reason)")) return nullptr;

  int32_t reason = 0;
  if (!GetInt32(env, argv[0], &reason)) {
    ThrowTypeError(env, "reason 必须是 int32");
    return nullptr;
  }

  return MakeBool(env, chiaki_quit_reason_is_error(static_cast<ChiakiQuitReason>(reason)));
}

napi_value TargetIsPs5Js(napi_env env, napi_callback_info info) {
  size_t argc = 1;
  napi_value argv[1];
  napi_get_cb_info(env, info, &argc, argv, nullptr, nullptr);
  if (!EnsureArgsCount(env, argc, 1, "targetIsPs5(target)")) return nullptr;

  int32_t target = 0;
  if (!GetInt32(env, argv[0], &target)) {
    ThrowTypeError(env, "target 必须是 int32");
    return nullptr;
  }

  return MakeBool(env, chiaki_target_is_ps5(static_cast<ChiakiTarget>(target)));
}

napi_value TimeNowMonotonicUsJs(napi_env env, napi_callback_info info) {
  (void)info;
  return MakeUint64(env, chiaki_time_now_monotonic_us());
}

napi_value TimeNowMonotonicMsJs(napi_env env, napi_callback_info info) {
  (void)info;
  return MakeUint64(env, chiaki_time_now_monotonic_ms());
}

napi_value ConnectVideoProfilePresetJs(napi_env env, napi_callback_info info) {
  size_t argc = 2;
  napi_value argv[2];
  napi_get_cb_info(env, info, &argc, argv, nullptr, nullptr);
  if (!EnsureArgsCount(env, argc, 2, "connectVideoProfilePreset(resolutionPreset, fpsPreset)")) return nullptr;

  int32_t resolution = 0;
  int32_t fps = 0;
  if (!GetInt32(env, argv[0], &resolution) || !GetInt32(env, argv[1], &fps)) {
    ThrowTypeError(env, "resolutionPreset/fpsPreset 必须是 int32");
    return nullptr;
  }

  ChiakiConnectVideoProfile profile{};
  chiaki_connect_video_profile_preset(
      &profile,
      static_cast<ChiakiVideoResolutionPreset>(resolution),
      static_cast<ChiakiVideoFPSPreset>(fps));

  napi_value obj;
  napi_create_object(env, &obj);
  SetNamedProperty(env, obj, "width", MakeUint32(env, profile.width));
  SetNamedProperty(env, obj, "height", MakeUint32(env, profile.height));
  SetNamedProperty(env, obj, "maxFps", MakeUint32(env, profile.max_fps));
  SetNamedProperty(env, obj, "bitrate", MakeUint32(env, profile.bitrate));
  SetNamedProperty(env, obj, "codec", MakeInt32(env, static_cast<int32_t>(profile.codec)));
  return obj;
}

napi_value DiscoveryHostStateStringJs(napi_env env, napi_callback_info info) {
  size_t argc = 1;
  napi_value argv[1];
  napi_get_cb_info(env, info, &argc, argv, nullptr, nullptr);
  if (!EnsureArgsCount(env, argc, 1, "discoveryHostStateString(state)")) return nullptr;

  int32_t state = 0;
  if (!GetInt32(env, argv[0], &state)) {
    ThrowTypeError(env, "state 必须是 int32");
    return nullptr;
  }

  return MakeStringOrNull(env, chiaki_discovery_host_state_string(static_cast<ChiakiDiscoveryHostState>(state)));
}

napi_value LogLevelCharJs(napi_env env, napi_callback_info info) {
  size_t argc = 1;
  napi_value argv[1];
  napi_get_cb_info(env, info, &argc, argv, nullptr, nullptr);
  if (!EnsureArgsCount(env, argc, 1, "logLevelChar(level)")) return nullptr;

  int32_t level = 0;
  if (!GetInt32(env, argv[0], &level)) {
    ThrowTypeError(env, "level 必须是 int32");
    return nullptr;
  }

  char c = chiaki_log_level_char(static_cast<ChiakiLogLevel>(level));
  char str[2] = {c, '\0'};
  napi_value out;
  napi_create_string_utf8(env, str, 1, &out);
  return out;
}

// -----------------------------
// Log API
// -----------------------------

napi_value LogCreateJs(napi_env env, napi_callback_info info) {
  size_t argc = 1;
  napi_value argv[1];
  napi_get_cb_info(env, info, &argc, argv, nullptr, nullptr);
  if (!EnsureArgsCount(env, argc, 1, "logCreate(levelMask)")) return nullptr;

  uint32_t level_mask = 0;
  if (!GetUint32(env, argv[0], &level_mask)) {
    ThrowTypeError(env, "levelMask 必须是 uint32");
    return nullptr;
  }

  auto handle = std::make_unique<LogHandle>();
  chiaki_log_init(&handle->log, level_mask, LogCaptureCb, handle.get());

  int32_t id = NextId();
  {
    std::lock_guard<std::mutex> lock(g_log_mutex);
    g_logs.emplace(id, std::move(handle));
  }

  return MakeInt32(env, id);
}

napi_value LogSetLevelJs(napi_env env, napi_callback_info info) {
  size_t argc = 2;
  napi_value argv[2];
  napi_get_cb_info(env, info, &argc, argv, nullptr, nullptr);
  if (!EnsureArgsCount(env, argc, 2, "logSetLevel(logId, levelMask)")) return nullptr;

  int32_t log_id = 0;
  uint32_t level_mask = 0;
  if (!GetInt32(env, argv[0], &log_id) || !GetUint32(env, argv[1], &level_mask)) {
    ThrowTypeError(env, "参数类型错误");
    return nullptr;
  }

  ChiakiLog *log = ResolveLog(log_id);
  if (!log) {
    ThrowError(env, "logId 不存在");
    return nullptr;
  }

  chiaki_log_set_level(log, level_mask);
  return MakeUndefined(env);
}

napi_value LogDestroyJs(napi_env env, napi_callback_info info) {
  size_t argc = 1;
  napi_value argv[1];
  napi_get_cb_info(env, info, &argc, argv, nullptr, nullptr);
  if (!EnsureArgsCount(env, argc, 1, "logDestroy(logId)")) return nullptr;

  int32_t log_id = 0;
  if (!GetInt32(env, argv[0], &log_id)) {
    ThrowTypeError(env, "logId 必须是 int32");
    return nullptr;
  }

  std::lock_guard<std::mutex> lock(g_log_mutex);
  g_logs.erase(log_id);
  return MakeUndefined(env);
}

napi_value LogPollJs(napi_env env, napi_callback_info info) {
  size_t argc = 1;
  napi_value argv[1];
  napi_get_cb_info(env, info, &argc, argv, nullptr, nullptr);
  if (!EnsureArgsCount(env, argc, 1, "logPoll(logId)")) return nullptr;

  int32_t log_id = 0;
  if (!GetInt32(env, argv[0], &log_id)) {
    ThrowTypeError(env, "logId 必须是 int32");
    return nullptr;
  }

  LogHandle *handle = nullptr;
  {
    std::lock_guard<std::mutex> lock(g_log_mutex);
    auto it = g_logs.find(log_id);
    if (it == g_logs.end()) {
      ThrowError(env, "logId 不存在");
      return nullptr;
    }
    handle = it->second.get();
  }

  std::vector<LogEntry> entries;
  {
    std::lock_guard<std::mutex> lock(handle->mutex);
    entries.swap(handle->entries);
  }

  napi_value arr;
  napi_create_array_with_length(env, entries.size(), &arr);
  for (size_t i = 0; i < entries.size(); ++i) {
    napi_value row;
    napi_create_object(env, &row);
    SetNamedProperty(env, row, "level", MakeUint32(env, entries[i].level));
    SetNamedProperty(env, row, "message", MakeString(env, entries[i].message));
    napi_set_element(env, arr, i, row);
  }
  return arr;
}

// -----------------------------
// Discovery API
// -----------------------------

napi_value DiscoveryServiceCreateJs(napi_env env, napi_callback_info info) {
  size_t argc = 2;
  napi_value argv[2];
  napi_get_cb_info(env, info, &argc, argv, nullptr, nullptr);
  if (!EnsureArgsCount(env, argc, 2, "discoveryServiceCreate(logId, options)")) return nullptr;

  int32_t log_id = 0;
  if (!GetInt32(env, argv[0], &log_id)) {
    ThrowTypeError(env, "logId 必须是 int32");
    return nullptr;
  }

  ChiakiLog *log = ResolveLog(log_id);
  if (!log) {
    ThrowError(env, "logId 不存在");
    return nullptr;
  }

  auto handle = std::make_unique<DiscoveryServiceHandle>();

  ChiakiDiscoveryServiceOptions options{};
  options.hosts_max = GetOptionalUint32(env, argv[1], "hostsMax", 16);
  options.host_drop_pings = GetOptionalUint32(env, argv[1], "hostDropPings", 3);
  options.ping_ms = GetOptionalUint32(env, argv[1], "pingMs", 500);
  options.ping_initial_ms = GetOptionalUint32(env, argv[1], "pingInitialMs", 50);
  options.broadcast_addrs = nullptr;
  options.broadcast_num = 0;

  // discovery service 必须提供 send_addr/send_addr_size
  sockaddr_storage send_addr{};
  int32_t family = GetOptionalInt32(env, argv[1], "family", 4);
  if (family == 6) {
    sockaddr_in6 in6{};
    in6.sin6_family = AF_INET6;
    inet_pton(AF_INET6, "FF02::1", &in6.sin6_addr);
    std::memcpy(&send_addr, &in6, sizeof(in6));
    options.send_addr_size = sizeof(in6);
  } else {
    sockaddr_in in4{};
    in4.sin_family = AF_INET;
    in4.sin_addr.s_addr = 0xffffffff;  // 255.255.255.255
    std::memcpy(&send_addr, &in4, sizeof(in4));
    options.send_addr_size = sizeof(in4);
  }
  options.send_addr = &send_addr;

  napi_value send_host_value;
  if (GetNamedProperty(env, argv[1], "sendHost", &send_host_value)) {
    bool ok = false;
    std::string send_host = GetString(env, send_host_value, &ok);
    if (ok && !send_host.empty()) {
      handle->send_host = std::move(send_host);
      options.send_host = handle->send_host.data();
    }
  }

  options.cb = DiscoveryServiceCb;
  options.cb_user = handle.get();

  ChiakiErrorCode err = chiaki_discovery_service_init(&handle->service, &options, log);
  if (err != CHIAKI_ERR_SUCCESS) {
    ThrowError(env, std::string("chiaki_discovery_service_init 失败: ") + chiaki_error_string(err));
    return nullptr;
  }
  handle->initialized = true;

  int32_t id = NextId();
  {
    std::lock_guard<std::mutex> lock(g_discovery_mutex);
    g_discovery_services.emplace(id, std::move(handle));
  }

  return MakeInt32(env, id);
}

napi_value DiscoveryServiceDestroyJs(napi_env env, napi_callback_info info) {
  size_t argc = 1;
  napi_value argv[1];
  napi_get_cb_info(env, info, &argc, argv, nullptr, nullptr);
  if (!EnsureArgsCount(env, argc, 1, "discoveryServiceDestroy(serviceId)")) return nullptr;

  int32_t service_id = 0;
  if (!GetInt32(env, argv[0], &service_id)) {
    ThrowTypeError(env, "serviceId 必须是 int32");
    return nullptr;
  }

  std::unique_ptr<DiscoveryServiceHandle> removed;
  {
    std::lock_guard<std::mutex> lock(g_discovery_mutex);
    auto it = g_discovery_services.find(service_id);
    if (it == g_discovery_services.end()) {
      return MakeUndefined(env);
    }
    removed = std::move(it->second);
    g_discovery_services.erase(it);
  }

  if (removed && removed->initialized) {
    chiaki_discovery_service_fini(&removed->service);
    removed->initialized = false;
  }

  return MakeUndefined(env);
}

napi_value DiscoveryServicePollHostsJs(napi_env env, napi_callback_info info) {
  size_t argc = 1;
  napi_value argv[1];
  napi_get_cb_info(env, info, &argc, argv, nullptr, nullptr);
  if (!EnsureArgsCount(env, argc, 1, "discoveryServicePollHosts(serviceId)")) return nullptr;

  int32_t service_id = 0;
  if (!GetInt32(env, argv[0], &service_id)) {
    ThrowTypeError(env, "serviceId 必须是 int32");
    return nullptr;
  }

  DiscoveryServiceHandle *handle = GetDiscoveryService(service_id);
  if (!handle) {
    ThrowError(env, "serviceId 不存在");
    return nullptr;
  }

  std::vector<DiscoveryHostSnapshot> hosts;
  uint64_t generation = 0;
  {
    std::lock_guard<std::mutex> lock(handle->mutex);
    hosts = handle->hosts;
    generation = handle->generation;
  }

  napi_value result;
  napi_create_object(env, &result);
  SetNamedProperty(env, result, "generation", MakeUint64(env, generation));

  napi_value arr;
  napi_create_array_with_length(env, hosts.size(), &arr);
  for (size_t i = 0; i < hosts.size(); ++i) {
    const auto &h = hosts[i];
    napi_value obj;
    napi_create_object(env, &obj);
    SetNamedProperty(env, obj, "ps5", MakeBool(env, h.ps5));
    SetNamedProperty(env, obj, "state", MakeInt32(env, static_cast<int32_t>(h.state)));
    SetNamedProperty(env, obj, "stateText", MakeStringOrNull(env, chiaki_discovery_host_state_string(h.state)));
    SetNamedProperty(env, obj, "target", MakeInt32(env, static_cast<int32_t>(h.target)));
    SetNamedProperty(env, obj, "hostRequestPort", MakeUint32(env, h.host_request_port));
    SetNamedProperty(env, obj, "hostAddr", MakeString(env, h.host_addr));
    SetNamedProperty(env, obj, "systemVersion", MakeString(env, h.system_version));
    SetNamedProperty(env, obj, "deviceDiscoveryProtocolVersion", MakeString(env, h.device_discovery_protocol_version));
    SetNamedProperty(env, obj, "hostName", MakeString(env, h.host_name));
    SetNamedProperty(env, obj, "hostType", MakeString(env, h.host_type));
    SetNamedProperty(env, obj, "hostId", MakeString(env, h.host_id));
    SetNamedProperty(env, obj, "runningAppTitleid", MakeString(env, h.running_app_titleid));
    SetNamedProperty(env, obj, "runningAppName", MakeString(env, h.running_app_name));
    napi_set_element(env, arr, i, obj);
  }

  SetNamedProperty(env, result, "hosts", arr);
  return result;
}

napi_value DiscoveryWakeupJs(napi_env env, napi_callback_info info) {
  size_t argc = 5;
  napi_value argv[5];
  napi_get_cb_info(env, info, &argc, argv, nullptr, nullptr);
  if (!EnsureArgsCount(env, argc, 5, "discoveryWakeup(logId, serviceIdOrNull, host, credential, ps5)")) return nullptr;

  int32_t log_id = 0;
  if (!GetInt32(env, argv[0], &log_id)) {
    ThrowTypeError(env, "logId 必须是 int32");
    return nullptr;
  }

  ChiakiLog *log = ResolveLog(log_id);
  if (!log) {
    ThrowError(env, "logId 不存在");
    return nullptr;
  }

  ChiakiDiscovery *discovery = nullptr;
  napi_valuetype service_type;
  napi_typeof(env, argv[1], &service_type);
  if (service_type != napi_null && service_type != napi_undefined) {
    int32_t service_id = 0;
    if (!GetInt32(env, argv[1], &service_id)) {
      ThrowTypeError(env, "serviceIdOrNull 必须是 int32/null");
      return nullptr;
    }

    DiscoveryServiceHandle *handle = GetDiscoveryService(service_id);
    if (!handle) {
      ThrowError(env, "serviceId 不存在");
      return nullptr;
    }
    discovery = &handle->service.discovery;
  }

  bool ok = false;
  std::string host = GetString(env, argv[2], &ok);
  if (!ok || host.empty()) {
    ThrowTypeError(env, "host 必须是非空字符串");
    return nullptr;
  }

  uint64_t credential = 0;
  if (!GetUint64(env, argv[3], &credential)) {
    ThrowTypeError(env, "credential 必须是 uint64(number/bigint)");
    return nullptr;
  }

  bool ps5 = false;
  if (!GetBool(env, argv[4], &ps5)) {
    ThrowTypeError(env, "ps5 必须是 bool");
    return nullptr;
  }

  ChiakiErrorCode err = chiaki_discovery_wakeup(log, discovery, host.c_str(), credential, ps5);
  return MakeInt32(env, err);
}

// -----------------------------
// Holepunch API
// -----------------------------

napi_value HolepunchGenerateClientDeviceUidJs(napi_env env, napi_callback_info info) {
  (void)info;
  char duid[CHIAKI_DUID_STR_SIZE] = {};
  size_t duid_size = sizeof(duid);
  ChiakiErrorCode err = chiaki_holepunch_generate_client_device_uid(duid, &duid_size);

  napi_value obj;
  napi_create_object(env, &obj);
  SetNamedProperty(env, obj, "code", MakeInt32(env, err));
  if (err == CHIAKI_ERR_SUCCESS) {
    SetNamedProperty(env, obj, "duid", MakeString(env, std::string(duid, duid_size > 0 ? duid_size - 1 : 0)));
  } else {
    SetNamedProperty(env, obj, "duid", MakeNull(env));
  }
  return obj;
}

napi_value HolepunchListDevicesJs(napi_env env, napi_callback_info info) {
  size_t argc = 3;
  napi_value argv[3];
  napi_get_cb_info(env, info, &argc, argv, nullptr, nullptr);
  if (!EnsureArgsCount(env, argc, 3, "holepunchListDevices(logId, oauthToken, consoleType)")) return nullptr;

  int32_t log_id = 0;
  if (!GetInt32(env, argv[0], &log_id)) {
    ThrowTypeError(env, "logId 必须是 int32");
    return nullptr;
  }

  ChiakiLog *log = ResolveLog(log_id);
  if (!log) {
    ThrowError(env, "logId 不存在");
    return nullptr;
  }

  bool ok = false;
  std::string token = GetString(env, argv[1], &ok);
  if (!ok || token.empty()) {
    ThrowTypeError(env, "oauthToken 必须是非空字符串");
    return nullptr;
  }

  int32_t console_type_i = 0;
  if (!GetInt32(env, argv[2], &console_type_i)) {
    ThrowTypeError(env, "consoleType 必须是 int32");
    return nullptr;
  }

  ChiakiHolepunchDeviceInfo *devices = nullptr;
  size_t count = 0;
  ChiakiErrorCode err = chiaki_holepunch_list_devices(
      token.c_str(),
      static_cast<ChiakiHolepunchConsoleType>(console_type_i),
      &devices,
      &count,
      log);

  napi_value result;
  napi_create_object(env, &result);
  SetNamedProperty(env, result, "code", MakeInt32(env, err));

  napi_value arr;
  napi_create_array_with_length(env, (err == CHIAKI_ERR_SUCCESS) ? count : 0, &arr);

  if (err == CHIAKI_ERR_SUCCESS && devices) {
    for (size_t i = 0; i < count; ++i) {
      napi_value row;
      napi_create_object(env, &row);
      SetNamedProperty(env, row, "type", MakeInt32(env, static_cast<int32_t>(devices[i].type)));
      SetNamedProperty(env, row, "deviceName", MakeString(env, devices[i].device_name));
      SetNamedProperty(env, row, "deviceUidHex", MakeString(env, BytesToHex(devices[i].device_uid, sizeof(devices[i].device_uid))));
      SetNamedProperty(env, row, "remoteplayEnabled", MakeBool(env, devices[i].remoteplay_enabled));
      napi_set_element(env, arr, i, row);
    }
    chiaki_holepunch_free_device_list(&devices);
  }

  SetNamedProperty(env, result, "devices", arr);
  return result;
}

napi_value HolepunchSessionCreateJs(napi_env env, napi_callback_info info) {
  size_t argc = 2;
  napi_value argv[2];
  napi_get_cb_info(env, info, &argc, argv, nullptr, nullptr);
  if (!EnsureArgsCount(env, argc, 2, "holepunchSessionCreate(logId, oauthToken)")) return nullptr;

  int32_t log_id = 0;
  if (!GetInt32(env, argv[0], &log_id)) {
    ThrowTypeError(env, "logId 必须是 int32");
    return nullptr;
  }

  ChiakiLog *log = ResolveLog(log_id);
  if (!log) {
    ThrowError(env, "logId 不存在");
    return nullptr;
  }

  bool ok = false;
  std::string token = GetString(env, argv[1], &ok);
  if (!ok || token.empty()) {
    ThrowTypeError(env, "oauthToken 必须是非空字符串");
    return nullptr;
  }

  auto handle = std::make_unique<HolepunchHandle>();
  handle->session = chiaki_holepunch_session_init(token.c_str(), log);
  if (!handle->session) {
    ThrowError(env, "chiaki_holepunch_session_init 失败");
    return nullptr;
  }

  int32_t id = NextId();
  {
    std::lock_guard<std::mutex> lock(g_holepunch_mutex);
    g_holepunch_sessions.emplace(id, std::move(handle));
  }

  return MakeInt32(env, id);
}

napi_value HolepunchSessionDestroyJs(napi_env env, napi_callback_info info) {
  size_t argc = 1;
  napi_value argv[1];
  napi_get_cb_info(env, info, &argc, argv, nullptr, nullptr);
  if (!EnsureArgsCount(env, argc, 1, "holepunchSessionDestroy(sessionId)")) return nullptr;

  int32_t id = 0;
  if (!GetInt32(env, argv[0], &id)) {
    ThrowTypeError(env, "sessionId 必须是 int32");
    return nullptr;
  }

  std::unique_ptr<HolepunchHandle> removed;
  {
    std::lock_guard<std::mutex> lock(g_holepunch_mutex);
    auto it = g_holepunch_sessions.find(id);
    if (it == g_holepunch_sessions.end()) {
      return MakeUndefined(env);
    }
    removed = std::move(it->second);
    g_holepunch_sessions.erase(it);
  }

  if (removed && removed->session) {
    chiaki_holepunch_session_fini(removed->session);
    removed->session = nullptr;
  }

  return MakeUndefined(env);
}

napi_value HolepunchSessionCreateRemoteJs(napi_env env, napi_callback_info info) {
  size_t argc = 1;
  napi_value argv[1];
  napi_get_cb_info(env, info, &argc, argv, nullptr, nullptr);
  if (!EnsureArgsCount(env, argc, 1, "holepunchSessionCreateRemote(sessionId)")) return nullptr;

  int32_t id = 0;
  if (!GetInt32(env, argv[0], &id)) {
    ThrowTypeError(env, "sessionId 必须是 int32");
    return nullptr;
  }

  HolepunchHandle *handle = GetHolepunchHandle(id);
  if (!handle || !handle->session) {
    ThrowError(env, "sessionId 不存在");
    return nullptr;
  }

  return MakeInt32(env, chiaki_holepunch_session_create(handle->session));
}

napi_value HolepunchSessionStartJs(napi_env env, napi_callback_info info) {
  size_t argc = 3;
  napi_value argv[3];
  napi_get_cb_info(env, info, &argc, argv, nullptr, nullptr);
  if (!EnsureArgsCount(env, argc, 3, "holepunchSessionStart(sessionId, deviceUidHex, consoleType)")) return nullptr;

  int32_t id = 0;
  if (!GetInt32(env, argv[0], &id)) {
    ThrowTypeError(env, "sessionId 必须是 int32");
    return nullptr;
  }

  HolepunchHandle *handle = GetHolepunchHandle(id);
  if (!handle || !handle->session) {
    ThrowError(env, "sessionId 不存在");
    return nullptr;
  }

  bool ok = false;
  std::string uid_hex = GetString(env, argv[1], &ok);
  if (!ok) {
    ThrowTypeError(env, "deviceUidHex 必须是字符串");
    return nullptr;
  }

  std::vector<uint8_t> uid;
  if (!HexToBytes(uid_hex, &uid) || uid.size() != 32) {
    ThrowTypeError(env, "deviceUidHex 必须是 32 字节(64 hex chars)");
    return nullptr;
  }

  int32_t console_type_i = 0;
  if (!GetInt32(env, argv[2], &console_type_i)) {
    ThrowTypeError(env, "consoleType 必须是 int32");
    return nullptr;
  }

  return MakeInt32(env, chiaki_holepunch_session_start(
      handle->session,
      uid.data(),
      static_cast<ChiakiHolepunchConsoleType>(console_type_i)));
}

napi_value HolepunchSessionUpnpDiscoverJs(napi_env env, napi_callback_info info) {
  size_t argc = 1;
  napi_value argv[1];
  napi_get_cb_info(env, info, &argc, argv, nullptr, nullptr);
  if (!EnsureArgsCount(env, argc, 1, "holepunchSessionUpnpDiscover(sessionId)")) return nullptr;

  int32_t id = 0;
  if (!GetInt32(env, argv[0], &id)) {
    ThrowTypeError(env, "sessionId 必须是 int32");
    return nullptr;
  }

  HolepunchHandle *handle = GetHolepunchHandle(id);
  if (!handle || !handle->session) {
    ThrowError(env, "sessionId 不存在");
    return nullptr;
  }

  return MakeInt32(env, chiaki_holepunch_upnp_discover(handle->session));
}

napi_value HolepunchSessionPunchHoleJs(napi_env env, napi_callback_info info) {
  size_t argc = 2;
  napi_value argv[2];
  napi_get_cb_info(env, info, &argc, argv, nullptr, nullptr);
  if (!EnsureArgsCount(env, argc, 2, "holepunchSessionPunchHole(sessionId, portType)")) return nullptr;

  int32_t id = 0;
  int32_t port_type_i = 0;
  if (!GetInt32(env, argv[0], &id) || !GetInt32(env, argv[1], &port_type_i)) {
    ThrowTypeError(env, "参数类型错误");
    return nullptr;
  }

  HolepunchHandle *handle = GetHolepunchHandle(id);
  if (!handle || !handle->session) {
    ThrowError(env, "sessionId 不存在");
    return nullptr;
  }

  return MakeInt32(env, chiaki_holepunch_session_punch_hole(
      handle->session,
      static_cast<ChiakiHolepunchPortType>(port_type_i)));
}

napi_value HolepunchSessionCancelJs(napi_env env, napi_callback_info info) {
  size_t argc = 2;
  napi_value argv[2];
  napi_get_cb_info(env, info, &argc, argv, nullptr, nullptr);
  if (!EnsureArgsCount(env, argc, 2, "holepunchSessionCancel(sessionId, stopThread)")) return nullptr;

  int32_t id = 0;
  bool stop_thread = false;
  if (!GetInt32(env, argv[0], &id) || !GetBool(env, argv[1], &stop_thread)) {
    ThrowTypeError(env, "参数类型错误");
    return nullptr;
  }

  HolepunchHandle *handle = GetHolepunchHandle(id);
  if (!handle || !handle->session) {
    ThrowError(env, "sessionId 不存在");
    return nullptr;
  }

  chiaki_holepunch_main_thread_cancel(handle->session, stop_thread);
  return MakeUndefined(env);
}

// -----------------------------
// Controller API
// -----------------------------

napi_value ControllerCreateJs(napi_env env, napi_callback_info info) {
  (void)info;
  auto handle = std::make_unique<ControllerHandle>();
  chiaki_controller_state_set_idle(&handle->state);

  int32_t id = NextId();
  {
    std::lock_guard<std::mutex> lock(g_controller_mutex);
    g_controllers.emplace(id, std::move(handle));
  }
  return MakeInt32(env, id);
}

napi_value ControllerDestroyJs(napi_env env, napi_callback_info info) {
  size_t argc = 1;
  napi_value argv[1];
  napi_get_cb_info(env, info, &argc, argv, nullptr, nullptr);
  if (!EnsureArgsCount(env, argc, 1, "controllerDestroy(controllerId)")) return nullptr;

  int32_t id = 0;
  if (!GetInt32(env, argv[0], &id)) {
    ThrowTypeError(env, "controllerId 必须是 int32");
    return nullptr;
  }

  std::lock_guard<std::mutex> lock(g_controller_mutex);
  g_controllers.erase(id);
  return MakeUndefined(env);
}

napi_value ControllerSetIdleJs(napi_env env, napi_callback_info info) {
  size_t argc = 1;
  napi_value argv[1];
  napi_get_cb_info(env, info, &argc, argv, nullptr, nullptr);
  if (!EnsureArgsCount(env, argc, 1, "controllerSetIdle(controllerId)")) return nullptr;

  int32_t id = 0;
  if (!GetInt32(env, argv[0], &id)) {
    ThrowTypeError(env, "controllerId 必须是 int32");
    return nullptr;
  }

  ControllerHandle *handle = GetController(id);
  if (!handle) {
    ThrowError(env, "controllerId 不存在");
    return nullptr;
  }

  chiaki_controller_state_set_idle(&handle->state);
  return MakeUndefined(env);
}

napi_value ControllerPatchJs(napi_env env, napi_callback_info info) {
  size_t argc = 2;
  napi_value argv[2];
  napi_get_cb_info(env, info, &argc, argv, nullptr, nullptr);
  if (!EnsureArgsCount(env, argc, 2, "controllerPatch(controllerId, patch)")) return nullptr;

  int32_t id = 0;
  if (!GetInt32(env, argv[0], &id)) {
    ThrowTypeError(env, "controllerId 必须是 int32");
    return nullptr;
  }

  ControllerHandle *handle = GetController(id);
  if (!handle) {
    ThrowError(env, "controllerId 不存在");
    return nullptr;
  }

  ApplyControllerPatchFromJs(env, argv[1], &handle->state);
  return MakeUndefined(env);
}

napi_value ControllerGetJs(napi_env env, napi_callback_info info) {
  size_t argc = 1;
  napi_value argv[1];
  napi_get_cb_info(env, info, &argc, argv, nullptr, nullptr);
  if (!EnsureArgsCount(env, argc, 1, "controllerGet(controllerId)")) return nullptr;

  int32_t id = 0;
  if (!GetInt32(env, argv[0], &id)) {
    ThrowTypeError(env, "controllerId 必须是 int32");
    return nullptr;
  }

  ControllerHandle *handle = GetController(id);
  if (!handle) {
    ThrowError(env, "controllerId 不存在");
    return nullptr;
  }

  return ControllerStateToJs(env, handle->state);
}

napi_value ControllerStartTouchJs(napi_env env, napi_callback_info info) {
  size_t argc = 3;
  napi_value argv[3];
  napi_get_cb_info(env, info, &argc, argv, nullptr, nullptr);
  if (!EnsureArgsCount(env, argc, 3, "controllerStartTouch(controllerId, x, y)")) return nullptr;

  int32_t id = 0;
  uint32_t x = 0;
  uint32_t y = 0;
  if (!GetInt32(env, argv[0], &id) || !GetUint32(env, argv[1], &x) || !GetUint32(env, argv[2], &y)) {
    ThrowTypeError(env, "参数类型错误");
    return nullptr;
  }

  ControllerHandle *handle = GetController(id);
  if (!handle) {
    ThrowError(env, "controllerId 不存在");
    return nullptr;
  }

  return MakeInt32(env, chiaki_controller_state_start_touch(&handle->state, static_cast<uint16_t>(x), static_cast<uint16_t>(y)));
}

napi_value ControllerStopTouchJs(napi_env env, napi_callback_info info) {
  size_t argc = 2;
  napi_value argv[2];
  napi_get_cb_info(env, info, &argc, argv, nullptr, nullptr);
  if (!EnsureArgsCount(env, argc, 2, "controllerStopTouch(controllerId, touchId)")) return nullptr;

  int32_t id = 0;
  uint32_t touch_id = 0;
  if (!GetInt32(env, argv[0], &id) || !GetUint32(env, argv[1], &touch_id)) {
    ThrowTypeError(env, "参数类型错误");
    return nullptr;
  }

  ControllerHandle *handle = GetController(id);
  if (!handle) {
    ThrowError(env, "controllerId 不存在");
    return nullptr;
  }

  chiaki_controller_state_stop_touch(&handle->state, static_cast<uint8_t>(touch_id));
  return MakeUndefined(env);
}

napi_value ControllerSetTouchPosJs(napi_env env, napi_callback_info info) {
  size_t argc = 4;
  napi_value argv[4];
  napi_get_cb_info(env, info, &argc, argv, nullptr, nullptr);
  if (!EnsureArgsCount(env, argc, 4, "controllerSetTouchPos(controllerId, touchId, x, y)")) return nullptr;

  int32_t id = 0;
  uint32_t touch_id = 0;
  uint32_t x = 0;
  uint32_t y = 0;
  if (!GetInt32(env, argv[0], &id) || !GetUint32(env, argv[1], &touch_id) || !GetUint32(env, argv[2], &x) || !GetUint32(env, argv[3], &y)) {
    ThrowTypeError(env, "参数类型错误");
    return nullptr;
  }

  ControllerHandle *handle = GetController(id);
  if (!handle) {
    ThrowError(env, "controllerId 不存在");
    return nullptr;
  }

  chiaki_controller_state_set_touch_pos(&handle->state, static_cast<uint8_t>(touch_id), static_cast<uint16_t>(x), static_cast<uint16_t>(y));
  return MakeUndefined(env);
}

napi_value ControllerOrJs(napi_env env, napi_callback_info info) {
  size_t argc = 3;
  napi_value argv[3];
  napi_get_cb_info(env, info, &argc, argv, nullptr, nullptr);
  if (!EnsureArgsCount(env, argc, 3, "controllerOr(outControllerId, aControllerId, bControllerId)")) return nullptr;

  int32_t out_id = 0;
  int32_t a_id = 0;
  int32_t b_id = 0;
  if (!GetInt32(env, argv[0], &out_id) || !GetInt32(env, argv[1], &a_id) || !GetInt32(env, argv[2], &b_id)) {
    ThrowTypeError(env, "参数类型错误");
    return nullptr;
  }

  ControllerHandle *out = GetController(out_id);
  ControllerHandle *a = GetController(a_id);
  ControllerHandle *b = GetController(b_id);
  if (!out || !a || !b) {
    ThrowError(env, "controllerId 不存在");
    return nullptr;
  }

  chiaki_controller_state_or(&out->state, &a->state, &b->state);
  return MakeUndefined(env);
}

napi_value ControllerEqualsJs(napi_env env, napi_callback_info info) {
  size_t argc = 2;
  napi_value argv[2];
  napi_get_cb_info(env, info, &argc, argv, nullptr, nullptr);
  if (!EnsureArgsCount(env, argc, 2, "controllerEquals(aControllerId, bControllerId)")) return nullptr;

  int32_t a_id = 0;
  int32_t b_id = 0;
  if (!GetInt32(env, argv[0], &a_id) || !GetInt32(env, argv[1], &b_id)) {
    ThrowTypeError(env, "参数类型错误");
    return nullptr;
  }

  ControllerHandle *a = GetController(a_id);
  ControllerHandle *b = GetController(b_id);
  if (!a || !b) {
    ThrowError(env, "controllerId 不存在");
    return nullptr;
  }

  return MakeBool(env, chiaki_controller_state_equals(&a->state, &b->state));
}

// -----------------------------
// Orientation API
// -----------------------------

napi_value OrientationTrackerCreateJs(napi_env env, napi_callback_info info) {
  (void)info;
  auto handle = std::make_unique<OrientationTrackerHandle>();
  chiaki_orientation_tracker_init(&handle->tracker);

  int32_t id = NextId();
  {
    std::lock_guard<std::mutex> lock(g_orientation_mutex);
    g_trackers.emplace(id, std::move(handle));
  }
  return MakeInt32(env, id);
}

napi_value OrientationTrackerDestroyJs(napi_env env, napi_callback_info info) {
  size_t argc = 1;
  napi_value argv[1];
  napi_get_cb_info(env, info, &argc, argv, nullptr, nullptr);
  if (!EnsureArgsCount(env, argc, 1, "orientationTrackerDestroy(trackerId)")) return nullptr;

  int32_t id = 0;
  if (!GetInt32(env, argv[0], &id)) {
    ThrowTypeError(env, "trackerId 必须是 int32");
    return nullptr;
  }

  std::lock_guard<std::mutex> lock(g_orientation_mutex);
  g_trackers.erase(id);
  return MakeUndefined(env);
}

napi_value AccelZeroCreateJs(napi_env env, napi_callback_info info) {
  size_t argc = 1;
  napi_value argv[1];
  napi_get_cb_info(env, info, &argc, argv, nullptr, nullptr);
  if (!EnsureArgsCount(env, argc, 1, "accelZeroCreate(realAccel)")) return nullptr;

  bool real_accel = false;
  if (!GetBool(env, argv[0], &real_accel)) {
    ThrowTypeError(env, "realAccel 必须是 bool");
    return nullptr;
  }

  auto handle = std::make_unique<AccelZeroHandle>();
  chiaki_accel_new_zero_set_inactive(&handle->accel, real_accel);

  int32_t id = NextId();
  {
    std::lock_guard<std::mutex> lock(g_orientation_mutex);
    g_accel_zeros.emplace(id, std::move(handle));
  }

  return MakeInt32(env, id);
}

napi_value AccelZeroDestroyJs(napi_env env, napi_callback_info info) {
  size_t argc = 1;
  napi_value argv[1];
  napi_get_cb_info(env, info, &argc, argv, nullptr, nullptr);
  if (!EnsureArgsCount(env, argc, 1, "accelZeroDestroy(accelZeroId)")) return nullptr;

  int32_t id = 0;
  if (!GetInt32(env, argv[0], &id)) {
    ThrowTypeError(env, "accelZeroId 必须是 int32");
    return nullptr;
  }

  std::lock_guard<std::mutex> lock(g_orientation_mutex);
  g_accel_zeros.erase(id);
  return MakeUndefined(env);
}

napi_value AccelZeroSetActiveJs(napi_env env, napi_callback_info info) {
  size_t argc = 5;
  napi_value argv[5];
  napi_get_cb_info(env, info, &argc, argv, nullptr, nullptr);
  if (!EnsureArgsCount(env, argc, 5, "accelZeroSetActive(accelZeroId, x, y, z, realAccel)")) return nullptr;

  int32_t id = 0;
  double x = 0;
  double y = 0;
  double z = 0;
  bool real_accel = false;
  if (!GetInt32(env, argv[0], &id) || !GetDouble(env, argv[1], &x) || !GetDouble(env, argv[2], &y) || !GetDouble(env, argv[3], &z) || !GetBool(env, argv[4], &real_accel)) {
    ThrowTypeError(env, "参数类型错误");
    return nullptr;
  }

  AccelZeroHandle *handle = GetAccelZero(id);
  if (!handle) {
    ThrowError(env, "accelZeroId 不存在");
    return nullptr;
  }

  chiaki_accel_new_zero_set_active(&handle->accel, static_cast<float>(x), static_cast<float>(y), static_cast<float>(z), real_accel);
  return MakeUndefined(env);
}

napi_value AccelZeroSetInactiveJs(napi_env env, napi_callback_info info) {
  size_t argc = 2;
  napi_value argv[2];
  napi_get_cb_info(env, info, &argc, argv, nullptr, nullptr);
  if (!EnsureArgsCount(env, argc, 2, "accelZeroSetInactive(accelZeroId, realAccel)")) return nullptr;

  int32_t id = 0;
  bool real_accel = false;
  if (!GetInt32(env, argv[0], &id) || !GetBool(env, argv[1], &real_accel)) {
    ThrowTypeError(env, "参数类型错误");
    return nullptr;
  }

  AccelZeroHandle *handle = GetAccelZero(id);
  if (!handle) {
    ThrowError(env, "accelZeroId 不存在");
    return nullptr;
  }

  chiaki_accel_new_zero_set_inactive(&handle->accel, real_accel);
  return MakeUndefined(env);
}

napi_value OrientationTrackerUpdateJs(napi_env env, napi_callback_info info) {
  size_t argc = 10;
  napi_value argv[10];
  napi_get_cb_info(env, info, &argc, argv, nullptr, nullptr);
  if (!EnsureArgsCount(env, argc, 10, "orientationTrackerUpdate(trackerId, gx, gy, gz, ax, ay, az, accelZeroIdOrNull, accelZeroApplied, timestampUs)")) return nullptr;

  int32_t tracker_id = 0;
  double gx = 0, gy = 0, gz = 0;
  double ax = 0, ay = 0, az = 0;
  bool accel_zero_applied = false;
  uint32_t timestamp_us = 0;

  if (!GetInt32(env, argv[0], &tracker_id) ||
      !GetDouble(env, argv[1], &gx) || !GetDouble(env, argv[2], &gy) || !GetDouble(env, argv[3], &gz) ||
      !GetDouble(env, argv[4], &ax) || !GetDouble(env, argv[5], &ay) || !GetDouble(env, argv[6], &az) ||
      !GetBool(env, argv[8], &accel_zero_applied) || !GetUint32(env, argv[9], &timestamp_us)) {
    ThrowTypeError(env, "参数类型错误");
    return nullptr;
  }

  OrientationTrackerHandle *tracker = GetTracker(tracker_id);
  if (!tracker) {
    ThrowError(env, "trackerId 不存在");
    return nullptr;
  }

  ChiakiAccelNewZero *accel_zero = nullptr;
  napi_valuetype accel_zero_type;
  napi_typeof(env, argv[7], &accel_zero_type);
  if (accel_zero_type != napi_null && accel_zero_type != napi_undefined) {
    int32_t accel_zero_id = 0;
    if (!GetInt32(env, argv[7], &accel_zero_id)) {
      ThrowTypeError(env, "accelZeroIdOrNull 必须是 int32/null");
      return nullptr;
    }

    AccelZeroHandle *az_handle = GetAccelZero(accel_zero_id);
    if (!az_handle) {
      ThrowError(env, "accelZeroId 不存在");
      return nullptr;
    }
    accel_zero = &az_handle->accel;
  }

  chiaki_orientation_tracker_update(
      &tracker->tracker,
      static_cast<float>(gx), static_cast<float>(gy), static_cast<float>(gz),
      static_cast<float>(ax), static_cast<float>(ay), static_cast<float>(az),
      accel_zero,
      accel_zero_applied,
      timestamp_us);

  return MakeUndefined(env);
}

napi_value OrientationTrackerApplyToControllerJs(napi_env env, napi_callback_info info) {
  size_t argc = 2;
  napi_value argv[2];
  napi_get_cb_info(env, info, &argc, argv, nullptr, nullptr);
  if (!EnsureArgsCount(env, argc, 2, "orientationTrackerApplyToController(trackerId, controllerId)")) return nullptr;

  int32_t tracker_id = 0;
  int32_t controller_id = 0;
  if (!GetInt32(env, argv[0], &tracker_id) || !GetInt32(env, argv[1], &controller_id)) {
    ThrowTypeError(env, "参数类型错误");
    return nullptr;
  }

  OrientationTrackerHandle *tracker = GetTracker(tracker_id);
  ControllerHandle *controller = GetController(controller_id);
  if (!tracker || !controller) {
    ThrowError(env, "trackerId 或 controllerId 不存在");
    return nullptr;
  }

  chiaki_orientation_tracker_apply_to_controller_state(&tracker->tracker, &controller->state);
  return MakeUndefined(env);
}

// -----------------------------
// Regist API
// -----------------------------

napi_value RegistCreateJs(napi_env env, napi_callback_info info) {
  size_t argc = 2;
  napi_value argv[2];
  napi_get_cb_info(env, info, &argc, argv, nullptr, nullptr);
  if (!EnsureArgsCount(env, argc, 2, "registCreate(logId, info)")) return nullptr;

  int32_t log_id = 0;
  if (!GetInt32(env, argv[0], &log_id)) {
    ThrowTypeError(env, "logId 必须是 int32");
    return nullptr;
  }

  if (!ResolveLog(log_id)) {
    ThrowError(env, "logId 不存在");
    return nullptr;
  }

  auto handle = std::make_unique<RegistHandle>();
  handle->log_id = log_id;

  handle->info.target = static_cast<ChiakiTarget>(GetOptionalInt32(env, argv[1], "target", static_cast<int32_t>(CHIAKI_TARGET_PS4_10)));

  napi_value host_value;
  bool ok = false;
  if (!GetNamedProperty(env, argv[1], "host", &host_value)) {
    ThrowTypeError(env, "info.host 必填");
    return nullptr;
  }
  handle->host = GetString(env, host_value, &ok);
  if (!ok || handle->host.empty()) {
    ThrowTypeError(env, "info.host 必须是非空字符串");
    return nullptr;
  }
  handle->info.host = handle->host.c_str();

  handle->info.broadcast = GetOptionalBool(env, argv[1], "broadcast", false);

  if (HasNamedProperty(env, argv[1], "psnOnlineId")) {
    napi_value online_id_value;
    if (GetNamedProperty(env, argv[1], "psnOnlineId", &online_id_value)) {
      handle->psn_online_id = GetString(env, online_id_value, &ok);
      if (ok && !handle->psn_online_id.empty()) {
        handle->info.psn_online_id = handle->psn_online_id.c_str();
      }
    }
  }

  if (HasNamedProperty(env, argv[1], "psnAccountId")) {
    napi_value account_id_value;
    if (GetNamedProperty(env, argv[1], "psnAccountId", &account_id_value)) {
      std::vector<uint8_t> account_id;
      if (!ValueToBytes(env, account_id_value, &account_id) || account_id.size() != CHIAKI_PSN_ACCOUNT_ID_SIZE) {
        ThrowTypeError(env, "info.psnAccountId 需要 8 字节 Buffer/hex");
        return nullptr;
      }
      std::memcpy(handle->psn_account_id.data(), account_id.data(), account_id.size());
      std::memcpy(handle->info.psn_account_id, handle->psn_account_id.data(), handle->psn_account_id.size());
    }
  }

  handle->info.pin = GetOptionalUint32(env, argv[1], "pin", 0);
  handle->info.console_pin = GetOptionalUint32(env, argv[1], "consolePin", 0);

  // 目前先桥接 GUI 常用注册路径（非 PSN holepunch regist）
  handle->info.holepunch_info = nullptr;
  handle->info.rudp = nullptr;

  int32_t id = NextId();
  {
    std::lock_guard<std::mutex> lock(g_regist_mutex);
    g_regists.emplace(id, std::move(handle));
  }

  return MakeInt32(env, id);
}

napi_value RegistStartJs(napi_env env, napi_callback_info info) {
  size_t argc = 1;
  napi_value argv[1];
  napi_get_cb_info(env, info, &argc, argv, nullptr, nullptr);
  if (!EnsureArgsCount(env, argc, 1, "registStart(registId)")) return nullptr;

  int32_t regist_id = 0;
  if (!GetInt32(env, argv[0], &regist_id)) {
    ThrowTypeError(env, "registId 必须是 int32");
    return nullptr;
  }

  RegistHandle *handle = GetRegist(regist_id);
  if (!handle) {
    ThrowError(env, "registId 不存在");
    return nullptr;
  }

  ChiakiLog *log = ResolveLog(handle->log_id);
  if (!log) {
    ThrowError(env, "logId 不存在");
    return nullptr;
  }

  ChiakiErrorCode err = chiaki_regist_start(&handle->regist, log, &handle->info, RegistCb, handle);
  if (err == CHIAKI_ERR_SUCCESS) {
    handle->started = true;
  }
  return MakeInt32(env, err);
}

napi_value RegistPollEventsJs(napi_env env, napi_callback_info info) {
  size_t argc = 1;
  napi_value argv[1];
  napi_get_cb_info(env, info, &argc, argv, nullptr, nullptr);
  if (!EnsureArgsCount(env, argc, 1, "registPollEvents(registId)")) return nullptr;

  int32_t regist_id = 0;
  if (!GetInt32(env, argv[0], &regist_id)) {
    ThrowTypeError(env, "registId 必须是 int32");
    return nullptr;
  }

  RegistHandle *handle = GetRegist(regist_id);
  if (!handle) {
    ThrowError(env, "registId 不存在");
    return nullptr;
  }

  std::vector<RegistEventSnapshot> events;
  {
    std::lock_guard<std::mutex> lock(handle->events_mutex);
    events.swap(handle->events);
  }

  napi_value arr;
  napi_create_array_with_length(env, events.size(), &arr);
  for (size_t i = 0; i < events.size(); ++i) {
    napi_value row;
    napi_create_object(env, &row);
    SetNamedProperty(env, row, "type", MakeInt32(env, static_cast<int32_t>(events[i].type)));

    if (events[i].has_host) {
      napi_value host;
      napi_create_object(env, &host);
      SetNamedProperty(env, host, "target", MakeInt32(env, static_cast<int32_t>(events[i].host.target)));
      SetNamedProperty(env, host, "serverNickname", MakeString(env, events[i].host.server_nickname));
      SetNamedProperty(env, host, "serverMacHex", MakeString(env, BytesToHex(events[i].host.server_mac, sizeof(events[i].host.server_mac))));
      SetNamedProperty(env, host, "rpRegistKeyHex", MakeString(env, BytesToHex(reinterpret_cast<const uint8_t *>(events[i].host.rp_regist_key), CHIAKI_SESSION_AUTH_SIZE)));
      SetNamedProperty(env, host, "rpKeyType", MakeUint32(env, events[i].host.rp_key_type));
      SetNamedProperty(env, host, "rpKeyHex", MakeString(env, BytesToHex(events[i].host.rp_key, sizeof(events[i].host.rp_key))));
      SetNamedProperty(env, host, "consolePin", MakeUint32(env, events[i].host.console_pin));
      SetNamedProperty(env, row, "registeredHost", host);
    }

    napi_set_element(env, arr, i, row);
  }

  return arr;
}

napi_value RegistStopJs(napi_env env, napi_callback_info info) {
  size_t argc = 1;
  napi_value argv[1];
  napi_get_cb_info(env, info, &argc, argv, nullptr, nullptr);
  if (!EnsureArgsCount(env, argc, 1, "registStop(registId)")) return nullptr;

  int32_t regist_id = 0;
  if (!GetInt32(env, argv[0], &regist_id)) {
    ThrowTypeError(env, "registId 必须是 int32");
    return nullptr;
  }

  RegistHandle *handle = GetRegist(regist_id);
  if (!handle) {
    ThrowError(env, "registId 不存在");
    return nullptr;
  }

  if (handle->started) {
    chiaki_regist_stop(&handle->regist);
  }
  return MakeUndefined(env);
}

napi_value RegistDestroyJs(napi_env env, napi_callback_info info) {
  size_t argc = 1;
  napi_value argv[1];
  napi_get_cb_info(env, info, &argc, argv, nullptr, nullptr);
  if (!EnsureArgsCount(env, argc, 1, "registDestroy(registId)")) return nullptr;

  int32_t regist_id = 0;
  if (!GetInt32(env, argv[0], &regist_id)) {
    ThrowTypeError(env, "registId 必须是 int32");
    return nullptr;
  }

  std::unique_ptr<RegistHandle> removed;
  {
    std::lock_guard<std::mutex> lock(g_regist_mutex);
    auto it = g_regists.find(regist_id);
    if (it == g_regists.end()) {
      return MakeUndefined(env);
    }
    removed = std::move(it->second);
    g_regists.erase(it);
  }

  if (removed && removed->started) {
    chiaki_regist_fini(&removed->regist);
    removed->started = false;
  }

  return MakeUndefined(env);
}

// -----------------------------
// Session API
// -----------------------------

napi_value SessionCreateJs(napi_env env, napi_callback_info info) {
  size_t argc = 2;
  napi_value argv[2];
  napi_get_cb_info(env, info, &argc, argv, nullptr, nullptr);
  if (!EnsureArgsCount(env, argc, 2, "sessionCreate(logId, connectInfo)")) return nullptr;

  int32_t log_id = 0;
  if (!GetInt32(env, argv[0], &log_id)) {
    ThrowTypeError(env, "logId 必须是 int32");
    return nullptr;
  }

  ChiakiLog *log = ResolveLog(log_id);
  if (!log) {
    ThrowError(env, "logId 不存在");
    return nullptr;
  }

  auto handle = std::make_unique<SessionHandle>();

  napi_value host_value;
  if (!GetNamedProperty(env, argv[1], "host", &host_value)) {
    ThrowTypeError(env, "connectInfo.host 必填");
    return nullptr;
  }

  bool ok = false;
  handle->host = GetString(env, host_value, &ok);
  if (!ok || handle->host.empty()) {
    ThrowTypeError(env, "connectInfo.host 必须是非空字符串");
    return nullptr;
  }

  std::vector<uint8_t> regist_key_bytes;
  std::vector<uint8_t> morning_bytes;

  napi_value regist_key_value;
  if (!GetNamedProperty(env, argv[1], "registKey", &regist_key_value) || !ValueToBytes(env, regist_key_value, &regist_key_bytes) || regist_key_bytes.size() != CHIAKI_SESSION_AUTH_SIZE) {
    ThrowTypeError(env, "connectInfo.registKey 需要 16 字节 Buffer/hex");
    return nullptr;
  }

  napi_value morning_value;
  if (!GetNamedProperty(env, argv[1], "morning", &morning_value) || !ValueToBytes(env, morning_value, &morning_bytes) || morning_bytes.size() != 0x10) {
    ThrowTypeError(env, "connectInfo.morning 需要 16 字节 Buffer/hex");
    return nullptr;
  }

  std::memcpy(handle->regist_key.data(), regist_key_bytes.data(), regist_key_bytes.size());
  std::memcpy(handle->morning.data(), morning_bytes.data(), morning_bytes.size());

  handle->connect_info = {};
  handle->connect_info.host = handle->host.c_str();
  std::memcpy(handle->connect_info.regist_key, handle->regist_key.data(), handle->regist_key.size());
  std::memcpy(handle->connect_info.morning, handle->morning.data(), handle->morning.size());

  int32_t target = GetOptionalInt32(env, argv[1], "target", static_cast<int32_t>(CHIAKI_TARGET_PS4_10));
  bool ps5 = GetOptionalBool(env, argv[1], "ps5", chiaki_target_is_ps5(static_cast<ChiakiTarget>(target)));
  handle->connect_info.ps5 = ps5;

  napi_value vp;
  if (GetNamedProperty(env, argv[1], "videoProfile", &vp)) {
    handle->connect_info.video_profile.width = static_cast<unsigned int>(GetOptionalUint32(env, vp, "width", 1280));
    handle->connect_info.video_profile.height = static_cast<unsigned int>(GetOptionalUint32(env, vp, "height", 720));
    handle->connect_info.video_profile.max_fps = static_cast<unsigned int>(GetOptionalUint32(env, vp, "maxFps", 60));
    handle->connect_info.video_profile.bitrate = static_cast<unsigned int>(GetOptionalUint32(env, vp, "bitrate", 10000));
    handle->connect_info.video_profile.codec = static_cast<ChiakiCodec>(GetOptionalInt32(env, vp, "codec", static_cast<int32_t>(CHIAKI_CODEC_H264)));
  } else {
    chiaki_connect_video_profile_preset(&handle->connect_info.video_profile, CHIAKI_VIDEO_RESOLUTION_PRESET_720p, CHIAKI_VIDEO_FPS_PRESET_60);
  }

  handle->connect_info.video_profile_auto_downgrade = GetOptionalBool(env, argv[1], "videoProfileAutoDowngrade", true);
  handle->connect_info.enable_keyboard = GetOptionalBool(env, argv[1], "enableKeyboard", true);
  handle->connect_info.enable_dualsense = GetOptionalBool(env, argv[1], "enableDualsense", true);
  handle->connect_info.audio_video_disabled = static_cast<ChiakiDisableAudioVideo>(GetOptionalInt32(env, argv[1], "audioVideoDisabled", 0));
  handle->connect_info.auto_regist = GetOptionalBool(env, argv[1], "autoRegist", false);
  handle->connect_info.packet_loss_max = GetOptionalDouble(env, argv[1], "packetLossMax", 0.0);

  if (HasNamedProperty(env, argv[1], "psnAccountId")) {
    napi_value account_id_value;
    if (GetNamedProperty(env, argv[1], "psnAccountId", &account_id_value)) {
      std::vector<uint8_t> account_id_bytes;
      if (!ValueToBytes(env, account_id_value, &account_id_bytes) || account_id_bytes.size() != CHIAKI_PSN_ACCOUNT_ID_SIZE) {
        ThrowTypeError(env, "connectInfo.psnAccountId 需要 8 字节 Buffer/hex");
        return nullptr;
      }
      std::memcpy(handle->psn_account_id.data(), account_id_bytes.data(), account_id_bytes.size());
      std::memcpy(handle->connect_info.psn_account_id, handle->psn_account_id.data(), handle->psn_account_id.size());
    }
  }

  if (HasNamedProperty(env, argv[1], "holepunchSessionId")) {
    napi_value hp_value;
    if (GetNamedProperty(env, argv[1], "holepunchSessionId", &hp_value)) {
      int32_t hp_id = 0;
      if (!GetInt32(env, hp_value, &hp_id)) {
        ThrowTypeError(env, "connectInfo.holepunchSessionId 必须是 int32");
        return nullptr;
      }
      HolepunchHandle *hp_handle = GetHolepunchHandle(hp_id);
      if (!hp_handle || !hp_handle->session) {
        ThrowError(env, "holepunchSessionId 不存在");
        return nullptr;
      }
      handle->connect_info.holepunch_session = hp_handle->session;
    }
  }

  ChiakiErrorCode err = chiaki_session_init(&handle->session, &handle->connect_info, log);
  if (err != CHIAKI_ERR_SUCCESS) {
    ThrowError(env, std::string("chiaki_session_init 失败: ") + chiaki_error_string(err));
    return nullptr;
  }

  // 绑定事件回调，供 Electron 轮询消费
  handle->session.event_cb = SessionEventCb;
  handle->session.event_cb_user = handle.get();

  handle->initialized = true;

  int32_t id = NextId();
  {
    std::lock_guard<std::mutex> lock(g_session_mutex);
    g_sessions.emplace(id, std::move(handle));
  }

  return MakeInt32(env, id);
}

napi_value SessionStartJs(napi_env env, napi_callback_info info) {
  size_t argc = 1;
  napi_value argv[1];
  napi_get_cb_info(env, info, &argc, argv, nullptr, nullptr);
  if (!EnsureArgsCount(env, argc, 1, "sessionStart(sessionId)")) return nullptr;

  int32_t session_id = 0;
  if (!GetInt32(env, argv[0], &session_id)) {
    ThrowTypeError(env, "sessionId 必须是 int32");
    return nullptr;
  }

  SessionHandle *handle = GetSession(session_id);
  if (!handle || !handle->initialized) {
    ThrowError(env, "sessionId 不存在");
    return nullptr;
  }

  return MakeInt32(env, chiaki_session_start(&handle->session));
}

napi_value SessionStopJs(napi_env env, napi_callback_info info) {
  size_t argc = 1;
  napi_value argv[1];
  napi_get_cb_info(env, info, &argc, argv, nullptr, nullptr);
  if (!EnsureArgsCount(env, argc, 1, "sessionStop(sessionId)")) return nullptr;

  int32_t session_id = 0;
  if (!GetInt32(env, argv[0], &session_id)) {
    ThrowTypeError(env, "sessionId 必须是 int32");
    return nullptr;
  }

  SessionHandle *handle = GetSession(session_id);
  if (!handle || !handle->initialized) {
    ThrowError(env, "sessionId 不存在");
    return nullptr;
  }

  return MakeInt32(env, chiaki_session_stop(&handle->session));
}

napi_value SessionJoinJs(napi_env env, napi_callback_info info) {
  size_t argc = 1;
  napi_value argv[1];
  napi_get_cb_info(env, info, &argc, argv, nullptr, nullptr);
  if (!EnsureArgsCount(env, argc, 1, "sessionJoin(sessionId)")) return nullptr;

  int32_t session_id = 0;
  if (!GetInt32(env, argv[0], &session_id)) {
    ThrowTypeError(env, "sessionId 必须是 int32");
    return nullptr;
  }

  SessionHandle *handle = GetSession(session_id);
  if (!handle || !handle->initialized) {
    ThrowError(env, "sessionId 不存在");
    return nullptr;
  }

  return MakeInt32(env, chiaki_session_join(&handle->session));
}

napi_value SessionDestroyJs(napi_env env, napi_callback_info info) {
  size_t argc = 1;
  napi_value argv[1];
  napi_get_cb_info(env, info, &argc, argv, nullptr, nullptr);
  if (!EnsureArgsCount(env, argc, 1, "sessionDestroy(sessionId)")) return nullptr;

  int32_t session_id = 0;
  if (!GetInt32(env, argv[0], &session_id)) {
    ThrowTypeError(env, "sessionId 必须是 int32");
    return nullptr;
  }

  std::unique_ptr<SessionHandle> removed;
  {
    std::lock_guard<std::mutex> lock(g_session_mutex);
    auto it = g_sessions.find(session_id);
    if (it == g_sessions.end()) {
      return MakeUndefined(env);
    }
    removed = std::move(it->second);
    g_sessions.erase(it);
  }

  if (removed && removed->initialized) {
    chiaki_session_fini(&removed->session);
    removed->initialized = false;
  }

  return MakeUndefined(env);
}

napi_value SessionSetControllerStateJs(napi_env env, napi_callback_info info) {
  size_t argc = 2;
  napi_value argv[2];
  napi_get_cb_info(env, info, &argc, argv, nullptr, nullptr);
  if (!EnsureArgsCount(env, argc, 2, "sessionSetControllerState(sessionId, controllerId)")) return nullptr;

  int32_t session_id = 0;
  int32_t controller_id = 0;
  if (!GetInt32(env, argv[0], &session_id) || !GetInt32(env, argv[1], &controller_id)) {
    ThrowTypeError(env, "参数类型错误");
    return nullptr;
  }

  SessionHandle *session = GetSession(session_id);
  ControllerHandle *controller = GetController(controller_id);
  if (!session || !session->initialized || !controller) {
    ThrowError(env, "sessionId 或 controllerId 不存在");
    return nullptr;
  }

  return MakeInt32(env, chiaki_session_set_controller_state(&session->session, &controller->state));
}

napi_value SessionSetLoginPinJs(napi_env env, napi_callback_info info) {
  size_t argc = 2;
  napi_value argv[2];
  napi_get_cb_info(env, info, &argc, argv, nullptr, nullptr);
  if (!EnsureArgsCount(env, argc, 2, "sessionSetLoginPin(sessionId, pin)")) return nullptr;

  int32_t session_id = 0;
  if (!GetInt32(env, argv[0], &session_id)) {
    ThrowTypeError(env, "sessionId 必须是 int32");
    return nullptr;
  }

  bool ok = false;
  std::string pin = GetString(env, argv[1], &ok);
  if (!ok) {
    ThrowTypeError(env, "pin 必须是字符串");
    return nullptr;
  }

  SessionHandle *session = GetSession(session_id);
  if (!session || !session->initialized) {
    ThrowError(env, "sessionId 不存在");
    return nullptr;
  }

  return MakeInt32(env, chiaki_session_set_login_pin(
      &session->session,
      reinterpret_cast<const uint8_t *>(pin.data()),
      pin.size()));
}

napi_value SessionGoHomeJs(napi_env env, napi_callback_info info) {
  size_t argc = 1;
  napi_value argv[1];
  napi_get_cb_info(env, info, &argc, argv, nullptr, nullptr);
  if (!EnsureArgsCount(env, argc, 1, "sessionGoHome(sessionId)")) return nullptr;

  int32_t session_id = 0;
  if (!GetInt32(env, argv[0], &session_id)) {
    ThrowTypeError(env, "sessionId 必须是 int32");
    return nullptr;
  }

  SessionHandle *session = GetSession(session_id);
  if (!session || !session->initialized) {
    ThrowError(env, "sessionId 不存在");
    return nullptr;
  }

  return MakeInt32(env, chiaki_session_go_home(&session->session));
}

napi_value SessionGoToBedJs(napi_env env, napi_callback_info info) {
  size_t argc = 1;
  napi_value argv[1];
  napi_get_cb_info(env, info, &argc, argv, nullptr, nullptr);
  if (!EnsureArgsCount(env, argc, 1, "sessionGoToBed(sessionId)")) return nullptr;

  int32_t session_id = 0;
  if (!GetInt32(env, argv[0], &session_id)) {
    ThrowTypeError(env, "sessionId 必须是 int32");
    return nullptr;
  }

  SessionHandle *session = GetSession(session_id);
  if (!session || !session->initialized) {
    ThrowError(env, "sessionId 不存在");
    return nullptr;
  }

  return MakeInt32(env, chiaki_session_goto_bed(&session->session));
}

napi_value SessionToggleMicrophoneJs(napi_env env, napi_callback_info info) {
  size_t argc = 2;
  napi_value argv[2];
  napi_get_cb_info(env, info, &argc, argv, nullptr, nullptr);
  if (!EnsureArgsCount(env, argc, 2, "sessionToggleMicrophone(sessionId, muted)")) return nullptr;

  int32_t session_id = 0;
  bool muted = false;
  if (!GetInt32(env, argv[0], &session_id) || !GetBool(env, argv[1], &muted)) {
    ThrowTypeError(env, "参数类型错误");
    return nullptr;
  }

  SessionHandle *session = GetSession(session_id);
  if (!session || !session->initialized) {
    ThrowError(env, "sessionId 不存在");
    return nullptr;
  }

  return MakeInt32(env, chiaki_session_toggle_microphone(&session->session, muted));
}

napi_value SessionConnectMicrophoneJs(napi_env env, napi_callback_info info) {
  size_t argc = 1;
  napi_value argv[1];
  napi_get_cb_info(env, info, &argc, argv, nullptr, nullptr);
  if (!EnsureArgsCount(env, argc, 1, "sessionConnectMicrophone(sessionId)")) return nullptr;

  int32_t session_id = 0;
  if (!GetInt32(env, argv[0], &session_id)) {
    ThrowTypeError(env, "sessionId 必须是 int32");
    return nullptr;
  }

  SessionHandle *session = GetSession(session_id);
  if (!session || !session->initialized) {
    ThrowError(env, "sessionId 不存在");
    return nullptr;
  }

  return MakeInt32(env, chiaki_session_connect_microphone(&session->session));
}

napi_value SessionPollEventsJs(napi_env env, napi_callback_info info) {
  size_t argc = 1;
  napi_value argv[1];
  napi_get_cb_info(env, info, &argc, argv, nullptr, nullptr);
  if (!EnsureArgsCount(env, argc, 1, "sessionPollEvents(sessionId)")) return nullptr;

  int32_t session_id = 0;
  if (!GetInt32(env, argv[0], &session_id)) {
    ThrowTypeError(env, "sessionId 必须是 int32");
    return nullptr;
  }

  SessionHandle *session = GetSession(session_id);
  if (!session || !session->initialized) {
    ThrowError(env, "sessionId 不存在");
    return nullptr;
  }

  std::vector<SessionEventSnapshot> events;
  {
    std::lock_guard<std::mutex> lock(session->events_mutex);
    events.swap(session->events);
  }

  napi_value arr;
  napi_create_array_with_length(env, events.size(), &arr);
  for (size_t i = 0; i < events.size(); ++i) {
    napi_set_element(env, arr, i, EventSnapshotToJs(env, events[i]));
  }

  return arr;
}

// -----------------------------
// 导出
// -----------------------------

napi_value Init(napi_env env, napi_value exports) {
  napi_property_descriptor desc[] = {
      // core
      {"libInit", nullptr, LibInitJs, nullptr, nullptr, nullptr, napi_default, nullptr},
      {"errorString", nullptr, ErrorStringJs, nullptr, nullptr, nullptr, napi_default, nullptr},
      {"rpVersionString", nullptr, RpVersionStringJs, nullptr, nullptr, nullptr, napi_default, nullptr},
      {"rpApplicationReasonString", nullptr, RpApplicationReasonStringJs, nullptr, nullptr, nullptr, napi_default, nullptr},
      {"quitReasonString", nullptr, QuitReasonStringJs, nullptr, nullptr, nullptr, napi_default, nullptr},
      {"quitReasonIsError", nullptr, QuitReasonIsErrorJs, nullptr, nullptr, nullptr, napi_default, nullptr},
      {"targetIsPs5", nullptr, TargetIsPs5Js, nullptr, nullptr, nullptr, napi_default, nullptr},
      {"timeNowMonotonicUs", nullptr, TimeNowMonotonicUsJs, nullptr, nullptr, nullptr, napi_default, nullptr},
      {"timeNowMonotonicMs", nullptr, TimeNowMonotonicMsJs, nullptr, nullptr, nullptr, napi_default, nullptr},
      {"connectVideoProfilePreset", nullptr, ConnectVideoProfilePresetJs, nullptr, nullptr, nullptr, napi_default, nullptr},
      {"discoveryHostStateString", nullptr, DiscoveryHostStateStringJs, nullptr, nullptr, nullptr, napi_default, nullptr},
      {"logLevelChar", nullptr, LogLevelCharJs, nullptr, nullptr, nullptr, napi_default, nullptr},

      // log
      {"logCreate", nullptr, LogCreateJs, nullptr, nullptr, nullptr, napi_default, nullptr},
      {"logSetLevel", nullptr, LogSetLevelJs, nullptr, nullptr, nullptr, napi_default, nullptr},
      {"logDestroy", nullptr, LogDestroyJs, nullptr, nullptr, nullptr, napi_default, nullptr},
      {"logPoll", nullptr, LogPollJs, nullptr, nullptr, nullptr, napi_default, nullptr},

      // discovery
      {"discoveryServiceCreate", nullptr, DiscoveryServiceCreateJs, nullptr, nullptr, nullptr, napi_default, nullptr},
      {"discoveryServiceDestroy", nullptr, DiscoveryServiceDestroyJs, nullptr, nullptr, nullptr, napi_default, nullptr},
      {"discoveryServicePollHosts", nullptr, DiscoveryServicePollHostsJs, nullptr, nullptr, nullptr, napi_default, nullptr},
      {"discoveryWakeup", nullptr, DiscoveryWakeupJs, nullptr, nullptr, nullptr, napi_default, nullptr},

      // holepunch
      {"holepunchGenerateClientDeviceUid", nullptr, HolepunchGenerateClientDeviceUidJs, nullptr, nullptr, nullptr, napi_default, nullptr},
      {"holepunchListDevices", nullptr, HolepunchListDevicesJs, nullptr, nullptr, nullptr, napi_default, nullptr},
      {"holepunchSessionCreate", nullptr, HolepunchSessionCreateJs, nullptr, nullptr, nullptr, napi_default, nullptr},
      {"holepunchSessionDestroy", nullptr, HolepunchSessionDestroyJs, nullptr, nullptr, nullptr, napi_default, nullptr},
      {"holepunchSessionCreateRemote", nullptr, HolepunchSessionCreateRemoteJs, nullptr, nullptr, nullptr, napi_default, nullptr},
      {"holepunchSessionStart", nullptr, HolepunchSessionStartJs, nullptr, nullptr, nullptr, napi_default, nullptr},
      {"holepunchSessionUpnpDiscover", nullptr, HolepunchSessionUpnpDiscoverJs, nullptr, nullptr, nullptr, napi_default, nullptr},
      {"holepunchSessionPunchHole", nullptr, HolepunchSessionPunchHoleJs, nullptr, nullptr, nullptr, napi_default, nullptr},
      {"holepunchSessionCancel", nullptr, HolepunchSessionCancelJs, nullptr, nullptr, nullptr, napi_default, nullptr},

      // controller
      {"controllerCreate", nullptr, ControllerCreateJs, nullptr, nullptr, nullptr, napi_default, nullptr},
      {"controllerDestroy", nullptr, ControllerDestroyJs, nullptr, nullptr, nullptr, napi_default, nullptr},
      {"controllerSetIdle", nullptr, ControllerSetIdleJs, nullptr, nullptr, nullptr, napi_default, nullptr},
      {"controllerPatch", nullptr, ControllerPatchJs, nullptr, nullptr, nullptr, napi_default, nullptr},
      {"controllerGet", nullptr, ControllerGetJs, nullptr, nullptr, nullptr, napi_default, nullptr},
      {"controllerStartTouch", nullptr, ControllerStartTouchJs, nullptr, nullptr, nullptr, napi_default, nullptr},
      {"controllerStopTouch", nullptr, ControllerStopTouchJs, nullptr, nullptr, nullptr, napi_default, nullptr},
      {"controllerSetTouchPos", nullptr, ControllerSetTouchPosJs, nullptr, nullptr, nullptr, napi_default, nullptr},
      {"controllerOr", nullptr, ControllerOrJs, nullptr, nullptr, nullptr, napi_default, nullptr},
      {"controllerEquals", nullptr, ControllerEqualsJs, nullptr, nullptr, nullptr, napi_default, nullptr},

      // orientation
      {"orientationTrackerCreate", nullptr, OrientationTrackerCreateJs, nullptr, nullptr, nullptr, napi_default, nullptr},
      {"orientationTrackerDestroy", nullptr, OrientationTrackerDestroyJs, nullptr, nullptr, nullptr, napi_default, nullptr},
      {"accelZeroCreate", nullptr, AccelZeroCreateJs, nullptr, nullptr, nullptr, napi_default, nullptr},
      {"accelZeroDestroy", nullptr, AccelZeroDestroyJs, nullptr, nullptr, nullptr, napi_default, nullptr},
      {"accelZeroSetActive", nullptr, AccelZeroSetActiveJs, nullptr, nullptr, nullptr, napi_default, nullptr},
      {"accelZeroSetInactive", nullptr, AccelZeroSetInactiveJs, nullptr, nullptr, nullptr, napi_default, nullptr},
      {"orientationTrackerUpdate", nullptr, OrientationTrackerUpdateJs, nullptr, nullptr, nullptr, napi_default, nullptr},
      {"orientationTrackerApplyToController", nullptr, OrientationTrackerApplyToControllerJs, nullptr, nullptr, nullptr, napi_default, nullptr},

      // regist
      {"registCreate", nullptr, RegistCreateJs, nullptr, nullptr, nullptr, napi_default, nullptr},
      {"registStart", nullptr, RegistStartJs, nullptr, nullptr, nullptr, napi_default, nullptr},
      {"registPollEvents", nullptr, RegistPollEventsJs, nullptr, nullptr, nullptr, napi_default, nullptr},
      {"registStop", nullptr, RegistStopJs, nullptr, nullptr, nullptr, napi_default, nullptr},
      {"registDestroy", nullptr, RegistDestroyJs, nullptr, nullptr, nullptr, napi_default, nullptr},

      // session
      {"sessionCreate", nullptr, SessionCreateJs, nullptr, nullptr, nullptr, napi_default, nullptr},
      {"sessionStart", nullptr, SessionStartJs, nullptr, nullptr, nullptr, napi_default, nullptr},
      {"sessionStop", nullptr, SessionStopJs, nullptr, nullptr, nullptr, napi_default, nullptr},
      {"sessionJoin", nullptr, SessionJoinJs, nullptr, nullptr, nullptr, napi_default, nullptr},
      {"sessionDestroy", nullptr, SessionDestroyJs, nullptr, nullptr, nullptr, napi_default, nullptr},
      {"sessionSetControllerState", nullptr, SessionSetControllerStateJs, nullptr, nullptr, nullptr, napi_default, nullptr},
      {"sessionSetLoginPin", nullptr, SessionSetLoginPinJs, nullptr, nullptr, nullptr, napi_default, nullptr},
      {"sessionGoHome", nullptr, SessionGoHomeJs, nullptr, nullptr, nullptr, napi_default, nullptr},
      {"sessionGoToBed", nullptr, SessionGoToBedJs, nullptr, nullptr, nullptr, napi_default, nullptr},
      {"sessionToggleMicrophone", nullptr, SessionToggleMicrophoneJs, nullptr, nullptr, nullptr, napi_default, nullptr},
      {"sessionConnectMicrophone", nullptr, SessionConnectMicrophoneJs, nullptr, nullptr, nullptr, napi_default, nullptr},
      {"sessionPollEvents", nullptr, SessionPollEventsJs, nullptr, nullptr, nullptr, napi_default, nullptr},
  };

  napi_define_properties(env, exports, sizeof(desc) / sizeof(desc[0]), desc);
  return exports;
}

}  // namespace

NAPI_MODULE(NODE_GYP_MODULE_NAME, Init)

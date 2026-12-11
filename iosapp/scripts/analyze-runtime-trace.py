#!/usr/bin/env python3
"""检查 PSRC iOS JSONL 和串流采样覆盖；缺省自动发现最近的导出。"""
import argparse
import json
import re
import shutil
import subprocess
import sys
from collections import Counter, defaultdict
from pathlib import Path


ROOT = Path(__file__).resolve().parents[2]
SAMPLES = {"networkHealthSnapshot": 1, "mediaHealthSnapshot": 2, "displayHealthSnapshot": 4}
DIMENSIONS = {"core", "lifecycle", "network", "recovery", "media_supply", "presentation", "input",
              "native_video", "frontend", "engine_log"}
FILE_BUDGETS = {"production": (8 * 1024**2, 4), "dev": (32 * 1024**2, 6)}
PRIVATE_KEYS = ("token", "credential", "secret", "password", "authorization", "accountid", "accountname",
                "statevalue", "callback", "nickname", "address", "rpkey", "rpregistkey", "duid", "servermac",
                "keyboardtext", "loginpin", "pairingpin", "cookie", "hostname")
PRIVATE_TEXT = re.compile(r"\b[a-z][a-z0-9+.-]{0,31}://|\bbearer\s+\S+|\b(?:\d{1,3}\.){3}\d{1,3}\b", re.I)
TRACE_FOLDER = Path("Library/Application Support/PSRC/RuntimeTrace")
REQUIRED = {
    "schemaVersion": int, "seq": int, "tsMs": int, "traceMode": str, "traceProfile": str,
    "dimension": str, "importance": str, "category": str, "domain": str, "event": str,
    "sessionId": str, "payload": dict,
}


def raw_order(path):
    try:
        stamp, segment = path.stem.rsplit("-", 2)[-2:]
        return int(stamp), int(segment)
    except ValueError:
        return path.stat().st_mtime_ns // 1_000_000, 0


def private_field(value):
    if isinstance(value, str):
        return PRIVATE_TEXT.search(value) is not None
    if isinstance(value, list):
        return any(private_field(item) for item in value)
    if not isinstance(value, dict):
        return False
    for key, item in value.items():
        name = key.lower().replace("_", "").replace("-", "")
        if name == "pin" or any(word in name for word in PRIVATE_KEYS):
            if item is not None and not isinstance(item, bool) and item not in ("<redacted>", "[redacted]"):
                return True
        if private_field(item):
            return True
    return False


def simulator_folders():
    if sys.platform != "darwin" or not shutil.which("xcrun"):
        return
    try:
        devices = subprocess.check_output(["xcrun", "simctl", "list", "devices", "booted", "--json"],
                                          stderr=subprocess.DEVNULL, timeout=3)
        for runtime in json.loads(devices)["devices"].values():
            for device in runtime:
                container = subprocess.run(["xcrun", "simctl", "get_app_container", device["udid"], "com.xuasir.psrc", "data"],
                                           capture_output=True, text=True, timeout=3)
                if container.returncode == 0 and container.stdout.strip():
                    yield Path(container.stdout.strip()) / TRACE_FOLDER
    except (OSError, ValueError, KeyError, subprocess.SubprocessError):
        return


def discover(source):
    if source and source.is_file():
        return [source]
    folders = [source] if source else [
        ROOT / "runtime-logs/ios", Path.cwd(), Path.home() / "Library/Containers/com.xuasir.psrc/Data" / TRACE_FOLDER,
        *simulator_folders(),
    ]
    candidates = []
    for folder in folders:
        if folder.is_dir():
            raw = sorted(folder.glob("runtime-trace-ios-*.jsonl"), key=raw_order)
            if raw:
                candidates.append(raw)
            candidates.extend([file] for file in folder.glob("PSRC-iOS-Trace-*.jsonl"))
    return max(candidates, key=lambda group: max(p.stat().st_mtime_ns for p in group), default=[])


def record_display_window(run, payload):
    # 只合并实际呈现且基线完整的窗口。旧日志与模拟器仍可做原有的结构/覆盖检查。
    if payload.get("presentationSource") != "drawablePresented" or payload.get("fps") is None:
        return
    span, originals, generated = (payload.get(key) for key in ("windowMs", "presentDelta", "generatedDelta"))
    if (type(span) not in (int, float) or span <= 0 or type(originals) is not int or originals < 0
            or type(generated) is not int or generated < 0):
        return
    mode = payload.get("generationMode") or ("inactive" if payload.get("generationPreference") else "off")
    if mode not in ("30->60", "60->120", "off", "inactive"):
        return
    group = run.setdefault("displayWindows", {}).setdefault(mode, {
        "windows": 0, "windowMs": 0, "originals": 0, "generated": 0, "activeWindows": 0,
        "latencyWindowSum": 0, "latencyWindows": 0, "maxWindowFlowP95Ms": None,
        "maxThermalState": None, "reducedMetalFXWindows": 0})
    group["windows"] += 1
    group["windowMs"] += span
    group["originals"] += originals
    group["generated"] += generated
    group["activeWindows"] += payload.get("genFPS") is not None
    group["reducedMetalFXWindows"] += payload.get("generatedMetalFXReduced") is True
    latency = payload.get("frameLatencyMs")
    if type(latency) in (int, float):
        group["latencyWindowSum"] += latency
        group["latencyWindows"] += 1
    for field, metric in (("maxWindowFlowP95Ms", "flowGPUP95Ms"), ("maxThermalState", "thermalState")):
        value = payload.get(metric)
        if type(value) in (int, float):
            group[field] = value if group[field] is None else max(group[field], value)


def display_summary(groups):
    results = {}
    for mode, group in groups.items():
        seconds = group["windowMs"] / 1000
        results[mode] = {
            "windows": group["windows"], "seconds": round(seconds, 3),
            "fps": round(group["originals"] / seconds, 2),
            "genFPS": round((group["originals"] + group["generated"]) / seconds, 2) if group["activeWindows"] else None,
            "generatedPresented": group["generated"],
            "meanWindowFrameLatencyMs": round(group["latencyWindowSum"] / group["latencyWindows"], 2) if group["latencyWindows"] else None,
            "maxWindowFlowP95Ms": group["maxWindowFlowP95Ms"], "maxThermalState": group["maxThermalState"],
            "reducedMetalFXWindows": group["reducedMetalFXWindows"]}
    return results


def analyze(files):
    rows = 0
    invalid = Counter()
    previous = {}
    profiles, domains, issues = Counter(), Counter(), Counter()
    requests = {}
    attempts = defaultdict(lambda: {"began": False, "ended": False, "generations": set(), "samples": {}, "lastIssueSeq": None})
    raw_profiles = []
    pressure = 0
    for path in files:
        file_profile = None
        with path.open("rb") as stream:
            for line in stream:
                try:
                    row = json.loads(line)
                except (ValueError, UnicodeError):
                    invalid["invalidJSON" if line.endswith(b"\n") else "truncatedTail"] += 1
                    continue
                if not isinstance(row, dict) or any(type(row.get(k)) is not t for k, t in REQUIRED.items()):
                    invalid["envelope"] += 1
                    continue
                if row["schemaVersion"] != 3 or row["seq"] < 1 or not row["sessionId"]:
                    invalid["contract"] += 1
                    continue
                rows += 1
                launch, seq, event, payload = row["sessionId"], row["seq"], row["event"], row["payload"]
                profile = row["traceProfile"]
                if file_profile is None:
                    file_profile = profile
                if (profile not in FILE_BUDGETS or profile != row["traceMode"] or row["dimension"] not in DIMENSIONS
                        or row["importance"] not in {"essential", "key", "debug", "raw"}
                        or row["category"] not in {"event", "state", "decision", "snapshot", "log"}
                        or (profile == "production" and row["importance"] in {"debug", "raw"})):
                    invalid["classification"] += 1
                if private_field(payload):
                    invalid["sensitivePayload"] += 1
                if seq <= previous.get(launch, 0):
                    invalid["outOfOrderSequence"] += 1
                previous[launch] = seq
                profiles[row["traceProfile"]] += 1
                domains[row["domain"]] += 1
                is_issue = event.endswith("Failed") or event in {"videoStalled", "streamInterrupted", "networkLost", "mediaStartupTimeout", "streamHealthDegraded"}
                if is_issue:
                    issues[event] += 1
                if event in {"requestStarted", "requestCompleted", "requestCancelled", "requestFailed"}:
                    operation = payload.get("operationId")
                    if isinstance(operation, str):
                        key = (launch, operation)
                        requests[key] = requests.get(key, 0) | (1 if event == "requestStarted" else 2)
                    else:
                        invalid["requestContext"] += 1
                if event == "traceBudgetNotice":
                    pressure += 1
                attempt = payload.get("attemptId")
                if not isinstance(attempt, str):
                    continue
                run = attempts[(launch, attempt)]
                if is_issue:
                    run["lastIssueSeq"] = seq
                if isinstance(payload.get("archive"), dict):
                    run["trimmedParts"] = payload["archive"].get("trimmedParts", 0)
                    run["partialStart"] = payload["archive"].get("partialStart", False)
                run["began"] |= event == "streamRequested"
                run["ended"] |= event in {"streamEnded", "streamFailed"}
                generation = payload.get("generation")
                if type(generation) is int:
                    run["generations"].add(generation)
                if event in SAMPLES:
                    sample = payload.get("sampleId")
                    if type(sample) is not int or type(generation) is not int:
                        invalid["sampleContext"] += 1
                        continue
                    if event == "displayHealthSnapshot":
                        record_display_window(run, payload)
                    key = (generation, sample)
                    run["samples"][key] = run["samples"].get(key, 0) | SAMPLES[event]
        if path.name.startswith("runtime-trace-ios-") and file_profile in FILE_BUDGETS:
            raw_profiles.append(file_profile)
            if path.stat().st_size > FILE_BUDGETS[file_profile][0]:
                invalid["fileBudget"] += 1
    if raw_profiles and len(raw_profiles) > FILE_BUDGETS[raw_profiles[-1]][1]:
        invalid["fileRetention"] += 1
    streams = []
    for (launch, attempt), run in attempts.items():
        masks = run["samples"].values()
        streams.append({"sessionId": launch, "attemptId": attempt, "lastIssueSeq": run["lastIssueSeq"],
                        "began": run["began"], "ended": run["ended"], "generations": sorted(run["generations"]),
                        "trimmedParts": run.get("trimmedParts", 0), "partialStart": run.get("partialStart", False),
                        "frameGeneration": display_summary(run.get("displayWindows", {})),
                        "completeWindows": sum(mask == 7 for mask in masks),
                        "partialWindows": sum(mask != 7 for mask in masks)})
    return {"files": [p.name for p in files], "validRows": rows, "invalid": dict(invalid),
            "profiles": dict(profiles), "domains": dict(domains), "issues": dict(issues),
            "requestPairs": {"complete": sum(mask == 3 for mask in requests.values()),
                             "startOnly": sum(mask == 1 for mask in requests.values()),
                             "endOnly": sum(mask == 2 for mask in requests.values())},
            "pressureNotices": pressure, "streams": streams}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source", type=Path, nargs="?", help="导出文件或原始日志目录")
    parser.add_argument("--strict", action="store_true", help="文件为空或结构/顺序校验失败时返回 2")
    args = parser.parse_args()
    try:
        files = discover(args.source)
        if not files:
            parser.exit(2, "未发现 iOS 日志，请传入 JSONL 文件或目录。\n")
        summary = analyze(files)
    except OSError as error:
        parser.exit(2, f"日志读取失败，系统错误码 {error.errno}。\n")
    print(json.dumps(summary, ensure_ascii=False, indent=2))
    return 2 if args.strict and (summary["invalid"] or not summary["validRows"]) else 0


if __name__ == "__main__":
    sys.exit(main())

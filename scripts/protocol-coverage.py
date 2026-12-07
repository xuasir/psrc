#!/usr/bin/env python3
"""隔离构建并量化正式协议源码；完整LLVM数据用于定位遗漏分支。"""
import argparse
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]
CRATES = [f"psengine-{name}" for name in
          ("discovery", "registry", "ctrl", "crypto", "takion", "stream", "remote")]
METRICS = ("lines", "functions", "regions", "branches")


def measure(data):
    files = []
    for unit in data["data"]:
        for file in unit["files"]:
            path = Path(file["filename"])
            try:
                relative = path.relative_to(ROOT)
            except ValueError:
                continue
            parts = relative.parts
            if len(parts) < 4 or parts[:1] != ("crates",) or parts[1] not in CRATES or parts[2] != "src":
                continue
            # 模块内测试保留在原始数据，指标仅统计生产映射。
            if "tests" in parts or path.name in ("tests.rs", "sequence_tests.rs"):
                continue
            summary = file["summary"]
            segments = file.get("segments", [])
            missed = set()
            for left, right in zip(segments, segments[1:]):
                if left[2] == 0 and left[3] and not left[5]:
                    missed.update(range(left[0], right[0] + (right[1] > 1)))
            files.append({"path": str(relative), "summary": summary,
                          "zero_count_segment_lines": sorted(missed),
                          "branches": file.get("branches", [])})
    totals = {}
    for crate in CRATES:
        selected = [f for f in files if f["path"].startswith(f"crates/{crate}/")]
        totals[crate] = {}
        for metric in METRICS:
            count = sum(f["summary"][metric]["count"] for f in selected)
            covered = sum(f["summary"][metric]["covered"] for f in selected)
            totals[crate][metric] = {"count": count, "covered": covered,
                                    "percent": round(100 * covered / count, 2) if count else None}
    return totals, sorted(files, key=lambda f: f["path"])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--tool", default="cargo-llvm-cov")
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--branch", action="store_true", help="开发测量启用实验性Rust分支插桩")
    args = parser.parse_args()
    tool = shutil.which(args.tool)
    if not tool:
        raise SystemExit("需要 cargo install cargo-llvm-cov --locked 和 rustup component add llvm-tools")
    with tempfile.TemporaryDirectory(prefix="psrc-protocol-coverage-") as scratch:
        work = Path(scratch)
        raw = work / "coverage.json"
        env = os.environ.copy()
        env["CARGO_LLVM_COV_TARGET_DIR"] = str(work / "target")
        if args.branch:
            env["RUSTC_BOOTSTRAP"] = "1"
            env["RUSTFLAGS"] = env.get("RUSTFLAGS", "") + " -Zcoverage-options=branch"
        command = [tool, "llvm-cov", "--tests", "--locked", "--offline", "--json",
                   "--output-path", str(raw)]
        for crate in CRATES:
            command.extend(["-p", crate])
        log = subprocess.run(command, cwd=ROOT, env=env, text=True, stdout=subprocess.PIPE,
                             stderr=subprocess.STDOUT)
        if log.returncode:
            print(log.stdout[-16000:])
            raise SystemExit(log.returncode)
        data = json.loads(raw.read_text())
        totals, files = measure(data)
        tests = re.findall(r"test result: ok\. (\d+) passed; (\d+) failed; (\d+) ignored", log.stdout)
        result = {
            "rust": subprocess.check_output(["rustc", "-vV"], text=True).strip(),
            "tool": subprocess.check_output([tool, "llvm-cov", "--version"], text=True).strip(),
            "scope": "7个psengine crate的src，排除独立测试模块；同文件内测仍包含于LLVM映射，按文件统计",
            "branch_mode": "experimental -Zcoverage-options=branch; RUSTC_BOOTSTRAP=1" if args.branch else "unmeasured",
            "command": "scripts/protocol-coverage.py --output <file>" + (" --branch" if args.branch else ""),
            "tests": {"passed": sum(int(t[0]) for t in tests), "failed": sum(int(t[1]) for t in tests),
                      "ignored": sum(int(t[2]) for t in tests)},
            "crates": totals, "files": files,
        }
        mapped={f["path"] for f in files}
        result["unmapped_source_files"]=[str(p.relative_to(ROOT)) for crate in CRATES
            for p in sorted((ROOT/"crates"/crate/"src").rglob("*.rs"))
            if str(p.relative_to(ROOT)) not in mapped and "tests" not in p.parts
            and "tests" not in p.stem and "constants" not in p.stem]
        args.output.parent.mkdir(parents=True, exist_ok=True)
        args.output.write_text(json.dumps(result, ensure_ascii=False, indent=2) + "\n")
        print(json.dumps({"tests": result["tests"], "crates": totals}, ensure_ascii=False))


if __name__ == "__main__":
    main()

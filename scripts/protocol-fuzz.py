#!/usr/bin/env python3
"""固定预算运行选定正式协议模糊入口，隔离并清理语料和编译产物。"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile

ROOT=Path(__file__).resolve().parents[1]
TARGETS=("wire_parsers", "media_units", "reliable_state", "network_state")


def seeds(target):
    if target=="network_state":
        traces=[[[1,2,0,3,0,0,0,0],[1,0,0,1,0,0,0,0],[1,1,0,2,0,0,0,0],[4,0,0,0,0,0,0,0],[2,9,0,0,0,0,0,0]],
                [[0,0,0,1,2,3,4,5]]*8+[[3,0,0,1,2,3,4,5]],
                [[1,0,0,1,0,0,0,0],[1,0,0,2,0,0,0,0]],
                [[1,1,0,1,0,0,0,0],[5,0,0,0,0,0,0,0]],
                [[1,0,0,1,0,0,0,0],[5,0,0,0,0,0,0,0]],
                [[6,0,0,0,0,0,0,0],[8,1,0,0,0,0,0,0]],[[7,0,0,0,0,0,0,0]]]
        return [bytes(value for row in trace for value in row) for trace in traces]
    if target=="wire_parsers":
        return [bytes([8,0,18,8,8,9,18,0,26,0,34,0]),bytes([8,2]),bytes(12),
                bytes.fromhex("c00a244f244f02300000"),
                b"HTTP/1.1 200 OK\r\nHost-Id: 001122334455\r\nHost-Type: PS5\r\n\r\n"]
    if target=="reliable_state":
        return [bytes([0,1,0,7,1,2,3,4,1,1,1,5,6,7,8,9]),
                bytes([1,1,1,2,3,4,5,6,0,1,0,7,1,1,1,1]),bytes(32)]
    rows=json.loads((ROOT/"crates/psengine-stream/tests/vectors/nonfirst-slices.json").read_text())["cases"]
    output=[bytes([row["codec"]])+bytes.fromhex(row["input"]) for row in rows]
    output.extend(bytes([row["codec"]|2])+bytes.fromhex(row["header"]) for row in rows)
    output.extend([bytes([0,0,0,0,1,0x65,0x80]),bytes([1,0,0,0,1,0x28,1,0x80])])
    standard=json.loads((ROOT/"fuzz/seeds/hevc-parameters.json").read_text())["inputs"]
    output.extend(bytes.fromhex(value) for value in standard)
    long_term=json.loads((ROOT/"fuzz/seeds/hevc-long-term.json").read_text())["inputs"]
    output.extend(bytes.fromhex(value) for value in long_term)
    return output


def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--tool",default="cargo-fuzz")
    parser.add_argument("--output",type=Path,required=True)
    parser.add_argument("--seconds",type=int,default=5)
    parser.add_argument("--seed",type=int,default=71171)
    parser.add_argument("--targets",nargs="+",choices=TARGETS,default=TARGETS,help="选取本轮受影响目标")
    parser.add_argument("--bootstrap",action="store_true",help="仅本次开发构建启用实验性ASan编译选项")
    args=parser.parse_args()
    if not 1<=args.seconds<=60: raise SystemExit("每个目标预算需要1..60秒")
    tool=shutil.which(args.tool)
    if not tool: raise SystemExit("需要 cargo install cargo-fuzz --locked")
    env=os.environ.copy()
    if args.bootstrap: env["RUSTC_BOOTSTRAP"]="1"
    with tempfile.TemporaryDirectory(prefix="psrc-protocol-fuzz-") as scratch:
        work=Path(scratch);target_dir=work/"target"
        targets=list(dict.fromkeys(args.targets))
        print(f"构建{len(targets)}个ASan模糊目标",flush=True)
        for target in targets:
            build=[tool,"build","--dev","--fuzz-dir",str(ROOT/"fuzz"),"--target-dir",str(target_dir),target]
            result=subprocess.run(build,cwd=ROOT,env=env,text=True,stdout=subprocess.PIPE,stderr=subprocess.STDOUT)
            if result.returncode:
                print(result.stdout[-16000:]);raise SystemExit(result.returncode)
        runs=[]
        for target in targets:
            corpus=work/target;corpus.mkdir();initial=seeds(target)
            for i,data in enumerate(initial): (corpus/str(i)).write_bytes(data)
            artifacts=work/(target+"-artifacts");artifacts.mkdir()
            command=[tool,"run","--dev","--fuzz-dir",str(ROOT/"fuzz"),"--target-dir",str(target_dir),target,str(corpus),"--",
                     f"-max_total_time={args.seconds}","-max_len=4096","-timeout=2","-rss_limit_mb=512",
                     f"-seed={args.seed}",f"-artifact_prefix={artifacts}/"]
            result=subprocess.run(command,cwd=ROOT,env=env,text=True,stdout=subprocess.PIPE,stderr=subprocess.STDOUT)
            log=result.stdout
            totals=re.findall(r"Done (\d+) runs in (\d+) second",log)
            metrics=re.findall(r"cov: (\d+) ft: (\d+)",log)
            crashes=[]
            for crash in artifacts.iterdir():
                payload=crash.read_bytes();destination=ROOT/"fuzz/regressions"/target/crash.name
                destination.parent.mkdir(parents=True,exist_ok=True);destination.write_bytes(payload)
                crashes.append({"path":str(destination.relative_to(ROOT)),"sha256":hashlib.sha256(payload).hexdigest()})
            run={"target":target,"initial_seeds":len(initial),"seed":args.seed,"seconds_budget":args.seconds,
                 "exit_code":result.returncode,"runs":int(totals[-1][0]) if totals else None,
                 "seconds":int(totals[-1][1]) if totals else None,
                 "coverage_points":int(metrics[-1][0]) if metrics else None,
                 "features":int(metrics[-1][1]) if metrics else None,"crashes":crashes}
            runs.append(run);print(json.dumps(run,ensure_ascii=False),flush=True)
            if result.returncode: print(log[-14000:])
        report={"rust":subprocess.check_output(["rustc","-vV"],text=True).strip(),
                "tool":subprocess.check_output([tool,"--version"],text=True).strip(),
                "sanitizer":"address","bootstrap":args.bootstrap,"max_input":4096,
                "timeout_seconds":2,"rss_limit_mb":512,"targets":runs}
        args.output.parent.mkdir(parents=True,exist_ok=True)
        args.output.write_text(json.dumps(report,ensure_ascii=False,indent=2)+"\n")
        if any(r["exit_code"] for r in runs): raise SystemExit(1)


if __name__=="__main__": main()

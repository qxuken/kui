"""Check the watch chapter, executable listing and recorded measurements.

Run from a trusted checkout. This executes the book's Lua code. The interactive
launch is separately exercised by check.py. No Markdown shell block is evaluated.
"""
import html
import json
from pathlib import Path
import re
import shutil
import subprocess
import tempfile

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
CHAPTER = ROOT / "docs/book/src/watch.md"
PROTOCOL = ROOT / "docs/watch-protocol.md"
KUI = ROOT / "target/release/kui"


def verify_book(tmp):
    chapter = CHAPTER.read_text()
    shell = re.findall(r"```sh\n(.*?)\n```", chapter, re.S)
    build = "cargo build --locked --release -p kui-cli --features watch-preview --target-dir target"
    assert shell == [
        build + "\ntarget/release/kui run experiments/watch-mux --no-rename --size 1024x870",
        'lab=$(mktemp -d)\ncp experiments/pulse/session.lua "$lab/session.lua"\ntouch "$lab/.kui-network-watch"',
        'target/release/kui run "$lab" --headless --no-rename',
    ], "Reconcile the chapter commands with the executable checks"
    subprocess.run(build.split(), cwd=ROOT, check=True)
    subprocess.run(["mdbook","build","docs/book","-d",tmp/"book"],cwd=ROOT,check=True)
    page = (tmp/"book/watch.html").read_text()
    assert 'watch.html' in (tmp/"book/toc.html").read_text()
    (listing,) = re.findall(r"```lua\n(.*?)\n```",chapter,re.S)
    assert listing in html.unescape(page)
    for doc in [CHAPTER,PROTOCOL,HERE/"README.md",HERE/"REVIEW.md"]:
        for ref in re.findall(r"\]\(([^)]+)\)", doc.read_text()):
            if "://" not in ref:
                assert (doc.parent/ref.split("#")[0]).exists(), (doc,ref)
    app=tmp/"example"
    app.mkdir()
    shutil.copyfile(ROOT/"experiments/pulse/session.lua",app/"session.lua")
    (app/".kui-network-watch").touch()
    (app/"main.lua").write_text(listing+"\n")
    run=subprocess.run([KUI,"run",app,"--headless","--no-rename"],
                       check=True,capture_output=True,text=True,timeout=12)
    assert run.stdout.strip()=="Queue depth 4", run
    print("Rendered listing passed:",run.stdout.strip())
    (app/".kui-network-watch").unlink()
    denied=subprocess.run([KUI,"run",app,"--headless","--no-rename"],
                          capture_output=True,text=True,timeout=12)
    assert denied.returncode!=0 and "build the preview and check the marker" in denied.stderr
    print("Missing marker rejected")


def check_pairs(file, cases, modes):
    rows=[json.loads(line) for line in (HERE/file).read_text().splitlines()]
    index={}
    for r in rows:
        key=(r["n"],r["link"],r["shape"],r["mode"])
        seq=index.setdefault(key,[])
        assert r["rep"]==len(seq)<2 and r["ms"]>=6000
        if r["mode"]!="current":
            assert r["accepted"]==r["attempts"]==1
        groups=r["groups"]
        assert sum(g["readers"] for g in groups.values())==r["n"]
        for g in groups.values():
            assert 0<=g["min_delivered"]*g["readers"]<=g["delivered"]<=g["published"]
            assert 0<=g["missing"]<=g["samples"] and g["samples"]>0
        seq.append(r)
    assert len(rows)==2*len(cases)*len(modes)
    for case in cases:
        for mode in modes:
            assert len(index[(*case,mode)])==2
    return index


def numbers(r):
    g=r["groups"]["normal"]
    return r["footprint"],r["cpu"],g["delivered"],g["min_delivered"],g["p95"],g["worst_age95"]


def close(label,number):
    # The table rounds decimal measurements to the displayed precision.
    decimals=len(label.split(".")[1]) if "." in label else 0
    assert abs(float(label.replace(",",""))-number)<=0.501*10**(-decimals), (label,number)


def verify_tables():
    readme=(HERE/"README.md").read_text()
    cases=[(1,0,"small"),(8,0,"small"),(32,0,"small"),(8,2,"small"),(32,2,"small"),
           (8,2,"slow"),(8,2,"mixed"),(8,2,"overload")]
    modes=["current","mux"]
    old=check_pairs("results.jsonl",cases,modes)
    lines=[line for line in readme.splitlines() if line.startswith(("| Local ","| Poor "))]
    for line,case in zip(lines,cases,strict=True):
        cells=line.strip("|").split("|")
        n,link,shape=case
        name=f"{'Local' if link==0 else 'Poor'} {n}"
        if shape!="small":
            name+=f" {shape}"
        assert cells[0].strip()==name,(cells[0],name)
        for cell,metric in zip(cells[1:],[0,1,4,5,2],strict=True):
            for mode,label in zip(modes,cell.strip().split(" → "),strict=True):
                values=[numbers(r)[metric] for r in old[(*case,mode)]]
                if case[-1]=="overload" and mode=="current" and metric in (4,5):
                    assert label==("no arrivals" if metric==4 else "mostly missing")
                    assert all(r["groups"]["normal"]["missing"]>600 for r in old[(*case,mode)])
                    assert not any(r["groups"]["normal"]["delivered"] for r in old[(*case,mode)])
                    continue
                interval=label.split("–")
                close(interval[0],min(values))
                close(interval[-1],max(values))
    modes.append("session")
    recent=check_pairs("session-results.jsonl",[cases[6],cases[4]],modes)
    lines=[line for line in readme.splitlines() if line.startswith(("| 8 mixed ","| 32 small "))]
    assert len(lines)==6
    seen=set()
    for line in lines:
        load,mode,*cols=[s.strip() for s in line.strip("|").split("|")]
        n,shape=load.split()
        key=(int(n),2,shape,mode)
        assert key not in seen
        seen.add(key)
        for rep,r in enumerate(recent[key]):
            assert r["groups"]["normal"]["missing"]==0
            for label,value in zip(cols,numbers(r),strict=True):
                close(label.split(" / ")[rep],value)
    print("Checked both ordinary-reader tables against 44 release runs")


if __name__=="__main__":
    with tempfile.TemporaryDirectory() as folder:
        verify_book(Path(folder))
    verify_tables()

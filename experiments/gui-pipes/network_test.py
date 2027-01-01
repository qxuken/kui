"""Exercise the real TLS socket and suspend complete native processes."""
import signal
import time
import tempfile
from pathlib import Path
from network import graph, launch_options, exit_on_signal, supervise, RECIPES, wait_for


def args(*more):
    return launch_options().parse_args(["--allow", "--interval", "100", *more])


def expect(path, status, timeout=7):
    end = time.monotonic()+timeout
    while time.monotonic()<end:
        if path.exists() and any(line.startswith(status+" ") for line in path.read_text().splitlines()):
            return
        time.sleep(.02)
    raise AssertionError((status, path.read_text() if path.exists() else "no events"))


def preview():
    a = args()
    a.allow = False
    with graph(a, test=True) as (d, ps):
        expect(d/"Reader1/events", "preview")
        time.sleep(.4)
        assert not (d/"Reader1/times").exists()
    with graph(args("--mismatch"), test=True) as (d, ps):
        expect(d/"Reader1/events", "incompatible")
        assert not (d/"Reader1/times").exists()
    print("Preview and incompatible reader received no data")


def suspend():
    with graph(args("--readers","2"), test=True) as (d, ps):
        a,b = d/"Reader1",d/"Reader2"
        expect(a/"events","live")
        expect(b/"events","live")
        wait_for(ps[1],a/"times")
        wait_for(ps[2],b/"times")
        ps[1].send_signal(signal.SIGSTOP)
        try:
            before=len((b/"times").read_text().splitlines())
            (d/"Source/revoke").touch()
            time.sleep(5.4)
            assert len((b/"times").read_text().splitlines())>before+10
        finally:
            ps[1].send_signal(signal.SIGCONT)
        expect(a/"events","denied")
        assert [s.split()[0] for s in (a/"events").read_text().splitlines()]==[
            "opening","live","expired","opening","denied"], (a/"events").read_text()
        assert all(s.split()[3]=="1" for s in (a/"times").read_text().splitlines())
        assert len((b/"times").read_text().splitlines())>15
        ps[0].kill()
        expect(b/"events","lost")
        print("Stalled reader expired and was denied on reopen. Sibling advanced and then observed server loss.")


def partition():
    with graph(args("--link", "local"), test=True) as (d, ps):
        log = d/"Reader1/events"
        expect(log,"live")
        ps[0].send_signal(signal.SIGSTOP)
        try:
            expect(log,"expired",6)
        finally:
            ps[0].send_signal(signal.SIGCONT)
        expect(log,"live 3")
        assert log.read_text().splitlines()[-1].startswith("live 3 "), log.read_text()
        print("Silent partition cleared the panels and reopened with a fresh generation")


def replacement():
    with tempfile.TemporaryDirectory() as folder:
        src = Path(folder)/"source.lua"
        src.write_text("""return {sample=function(n)
          local rows=n==1 and {} or {{id="new",ms=n,category="c",bytes=0,label="alt"}}
          return {issuer=n>12 and "changed" or "lab",dataset="samples",rows=rows}
        end}""")
        with graph(args("--recipe","samples","--panel","context","--link","local"),
                   test=True,provider=src) as (d,ps):
            log=d/"Reader1/events"
            expect(log,"live")
            expect(log,"withdrawn")
            lines=(d/"Reader1/times").read_text().splitlines()
            assert any(line.split()[4]=="1" for line in lines)
            assert max(int(line.split()[0]) for line in lines)<=12
            print("Alternate producer and context panel worked. Identity change withdrew the watch.")
        mapper = Path(folder)/"pass.lua"
        mapper.write_text('return {dataset="out",transform=function(c) return c.rows end}')
        RECIPES["pass"] = (src, [mapper], "local.transform", "out", "pass@1", "test", "test")
        try:
            with graph(args("--recipe","pass","--link","local"),test=True) as (d,ps):
                log=d/"Reader1/events"
                expect(log,"live")
                expect(log,"withdrawn")
                print("A mapper could not mask the change of source")
        finally:
            del RECIPES["pass"]


def supervision():
    import threading
    with graph(args("--readers","2"), test=True) as (d, ps):
        log = d/"Reader2/times"
        expect(d/"Reader1/events","live")
        expect(d/"Reader2/events","live")
        result=[]
        supervisor=threading.Thread(target=lambda:result.append(supervise(ps)))
        supervisor.start()
        ps[1].kill()
        wait_for(ps[2],log)
        before=log.stat().st_size
        time.sleep(.9)
        assert supervisor.is_alive() and log.stat().st_size>before
        ps[2].terminate()
        supervisor.join(2)
        assert result==[1]
        print("Sibling progressed after a reader crash")
    with graph(args(),test=True) as (d,ps):
        expect(d/"Reader1/events","live")
        (d/"Source/revoke").touch()
        expect(d/"Reader1/events","denied")
        times=d/"Source/times"
        size=times.stat().st_size
        time.sleep(.6)
        assert times.stat().st_size==size
        print("Sampling stopped after last revocation")


if __name__=="__main__":
    exit_on_signal()
    preview()
    suspend()
    partition()
    replacement()
    supervision()

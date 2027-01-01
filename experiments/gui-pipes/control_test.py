"""Withhold data credit while the UI and control connection stay responsive."""
import json
import time

from network import graph, launch_options, exit_on_signal
from network_test import expect


def trial(link, single, deny=True):
    args = launch_options().parse_args(["--link",link,"--allow","--interval","20"])
    args.single_lane = single
    with graph(args,test="hold") as (d,procs):
        events = d/"Reader1/events"
        expect(events,"live")
        time.sleep(.2)
        start = time.monotonic()
        if deny:
            (d/"Source/revoke").touch()
        expect(events, "denied" if deny and not single else "expired", 6)
        elapsed = round(1000*(time.monotonic()-start))
        assert len((d/"Reader1/times").read_text().splitlines())==1
        if deny and not single:
            assert elapsed<1200 and "expired" not in events.read_text()
        else:
            assert 3500<=elapsed<=5500
        return dict(link=link,control=not single,revoke=deny,ms=elapsed,
                    result=events.read_text().splitlines()[-1].split()[0])


if __name__=="__main__":
    exit_on_signal()
    for case in [("local", True), ("poor", True), ("poor", False, False)] + [
            (l,False) for _ in range(5) for l in ("local","poor")]:
        print(json.dumps(trial(*case)),flush=True)

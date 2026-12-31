"""Sample the complete warmed graph, including skipped publications."""
import json
from math import ceil
from bisect import bisect_right
import sys
import time
from native_cost import resources
from network import graph, launch_options, wait_for, exit_on_signal


def sample(procs):
    assert all(p.poll() is None for p in procs)
    return list(zip(*(resources(p.pid) for p in procs)))


def measure(link, readers, interval, span, recipe, control=True):
    args = launch_options().parse_args(["--allow", "--link", link, "--readers", str(readers),
                                       "--interval", str(interval), "--recipe", recipe])
    args.single_lane=not control
    with graph(args, test=True) as (folder, ps):
        paths = [folder/f"Reader{i+1}"/"times" for i in range(readers)]
        for p, path in zip(ps[1:], paths):
            wait_for(p, path)
        time.sleep(.5)
        a = sample(ps)
        begin = time.time()*1000
        offset = begin-time.monotonic()*1000
        time.sleep(span)
        end = time.time()*1000
        drift = end-time.monotonic()*1000-offset
        b = sample(ps)
        time.sleep(.65)
        source = {int(i):float(t) for i,t in
                  (s.split() for s in (folder/"Source/times").read_text().splitlines())}
        sent = {i:t for i,t in source.items() if begin<=t<end}
        latencies, gaps, sizes, counts, ages = [], [], [], [], []
        freshness, timers = [], []
        for path in paths:
            arrivals, stamps, scheduled = [], [], []
            seen = set()
            prev = None
            for line in path.read_text().splitlines():
                i,t,n,g,_,kind,num = line.split()
                assert g=="1", "unexpected reconnect"
                if kind != "replace":
                    continue
                i,t = int(i),float(t)
                # A reader can append again after the source log snapshot.
                # Post-window publications cannot affect either metric.
                if t>=end and i not in sent:
                    continue
                arrivals.append(t)
                stamps.append(source[i])
                scheduled.append(int(num))
                if i in sent:
                    assert i not in seen
                    seen.add(i)
                    sizes.append(int(n))
                    latencies.append(t-sent[i])
                    gaps.append(t-prev[1])
                    ages.append(t-source[prev[0]])  # age just before the next delivery
                prev = i,t
            # Sample the latest received publication at every millisecond,
            # including the final interval and any time without deliveries.
            assert arrivals[0]<=begin and arrivals==sorted(arrivals)
            age = sorted(t-stamps[bisect_right(arrivals,t)-1]
                         for t in range(ceil(begin),ceil(end)))
            freshness.append(round(age[ceil(.95*len(age))-1],2))
            timers.append(scheduled[bisect_right(arrivals,end)-1]-
                          scheduled[bisect_right(arrivals,begin)-1])
            counts.append(len(seen))
        assert min(latencies)>=0 and min(counts)>0 and abs(drift)<3
        cpu = [1000*(v-u) for u,v in zip(a[0],b[0])]
        def pct(data, p=95):
            return round(sorted(data)[ceil(len(data)*p/100)-1],3)
        return dict(link=link, control=control, recipe=recipe, readers=readers, interval=interval,
                    seconds=round((end-begin)/1000,3), drift_ms=round(drift,3),
                    sent=len(sent), delivered=counts, expected=len(sent)*readers,
                    age_p95_by_reader_ms=freshness, worst_age_p95_ms=max(freshness),
                    scheduled_timers=timers,
                    p50_ms=pct(latencies,50), p95_ms=pct(latencies),
                    gap_p95_ms=pct(gaps), peak_age_p95_ms=pct(ages),
                    footprint_mib=round(sum(b[2]),2), rss_mib=round(sum(b[1]),2),
                    cpu_pct=round(100*sum(cpu)/(end-begin),2),
                    cpu_ms_per_publish=round(sum(cpu)/len(sent),3),
                    source_cpu_ms_per_publish=round(cpu[0]/len(sent),3),
                    mean_bytes=round(sum(sizes)/len(sizes),1))


if __name__ == "__main__":
    exit_on_signal()
    cases = [(link, n, interval, secs, "archive")
             for interval,secs in [(400,8),(50,5)] for link in ["local","poor"] for n in [1,8]]
    cases += [("poor",8,50,5,"captures"), ("local",8,50,5,"captures")]
    for case in (reversed(cases) if "--reverse" in sys.argv else cases):
        print(json.dumps(measure(*case)), flush=True)

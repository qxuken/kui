"""Short paired sweeps. Reverse the order of control and baseline for replication."""
import json
import sys
from network_cost import measure, exit_on_signal

exit_on_signal()
cases = [('local',1,50,4,'archive'),('local',8,50,4,'captures'),
         ('poor',8,50,5,'captures'),('poor',8,400,6,'archive')]
for case in cases:
    for control in ([True,False] if '--reverse' in sys.argv else [False,True]):
        print(json.dumps(measure(*case,control=control)),flush=True)

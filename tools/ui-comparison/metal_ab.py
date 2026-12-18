"""Run the same release binary with direct Metal disabled and enabled."""
import json
import os
import tempfile
from run import run

with tempfile.TemporaryDirectory() as tmp:
    for trial in range(-1, 4):
        for i, scene in enumerate(('text', 'repeat')):
            for mode in ('01' if (trial + i) % 2 == 0 else '10'):
                os.environ['KUI_NATIVE_METAL'] = mode
                row = run('kui', scene, tmp, .3 if trial == -1 else 1.5)
                if trial >= 0:
                    row['name'] = 'native' if mode == '1' else 'wgpu'
                    print(json.dumps(dict(trial=trial, **row)), flush=True)

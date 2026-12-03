from concurrent.futures import ThreadPoolExecutor
import os
from pathlib import Path
import subprocess

root = Path(__file__).resolve().parent

def run(name):
    output = root / 'repeat' / name
    output.mkdir(parents=True,exist_ok=True)
    with (output/'run.log').open('w') as log:
        subprocess.run([root/'scratch/target/release/s5','bites', root/'inputs'/f'{name}.json',output],
                       env={**os.environ,'RAYON_NUM_THREADS':'1','S5_TRACE_BITE_LOAD':'1'},
                       stdout=log,stderr=subprocess.STDOUT,check=True)
    print(name, 'complete', flush=True)

with ThreadPoolExecutor(max_workers=3) as pool:
    list(pool.map(run, ['manifold-1','manifold-2','mold-1']))

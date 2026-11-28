"""Idle wake-up checks, run inside run.py's namespace.

docs/design/native-backend.md, "Sleeping when idle". A Shingle with
nothing to do should sleep in its event loop until a descriptor or a
deadline wakes it, as Wayfire does, and not wake on a fixed tick. The
group `idle` starts each Shingle below, lets it settle, then reads its
threads' context switches and its CPU time from /proc over a quiet
period (60 s, or `SHINGLE_IDLE_SECONDS`) with only an idle IPC
connection open:

- `shingle --headless`;
- `shingle --backend offscreen` with no client;
- `shingle --backend offscreen` with one static `wl_probe --pattern`
  window mapped.

The event loop runs on the main thread, so its voluntary context
switches per second are the loop's wake-ups. Each run passes when they
are at most `MAX_WAKES_PER_SECOND`; the switches of every thread and
the CPU seconds per minute are printed as INFO lines for the record.

Signals go through `run.signal_checked`, via checks.py's Shingle and
Client helpers.
"""

import os
import time

import checks

xw = checks.xw
GROUPS = ('idle',)
# The loop's safety cap is one wake-up a second; a little slack covers
# the wake-ups of the sampling itself and of settling work.
MAX_WAKES_PER_SECOND = 2.0
DEFAULT_SECONDS = 60.0
SETTLE_SECONDS = 5.0
SECONDS_VARIABLE = 'SHINGLE_IDLE_SECONDS'
PROBE = 'idle-pattern'

def parse_switches(text):
  """(voluntary, nonvoluntary) context switches from the text of
  /proc/PID/task/TID/status."""
  voluntary = nonvoluntary = 0
  for line in text.splitlines():
    name, _, rest = line.partition(':')
    if name == 'voluntary_ctxt_switches':
      voluntary = int(rest.strip())
    elif name == 'nonvoluntary_ctxt_switches':
      nonvoluntary = int(rest.strip())
  return voluntary, nonvoluntary

def read_text(path):
  """The text of `path`, or None when it is gone (a thread that ended)."""
  try:
    with open(path) as file:
      return file.read()
  except (FileNotFoundError, ProcessLookupError):
    return None

def sample(pid, clock=time.monotonic):
  """{'time', 'main', 'threads', 'cpu'} of process `pid`: the main
  thread's voluntary switches, the voluntary plus nonvoluntary switches
  of every live thread, and the process's CPU seconds."""
  main = 0
  total = 0
  for tid in os.listdir(f'/proc/{pid}/task'):
    text = read_text(f'/proc/{pid}/task/{tid}/status')
    if text is None:
      continue
    voluntary, nonvoluntary = parse_switches(text)
    total += voluntary + nonvoluntary
    if tid == str(pid):
      main = voluntary
  return {
      'time': clock(),
      'main': main,
      'threads': total,
      'cpu': checks.process_cpu_seconds(pid),
  }

def rates(before, after):
  """{'wakes', 'switches', 'cpu_per_minute'} between two samples: the
  main thread's voluntary switches per second, every thread's switches
  per second and CPU seconds per minute. Threads that ended in between
  take their switches with them, so `switches` is a lower bound."""
  seconds = max(after['time'] - before['time'], 1e-9)
  return {
      'wakes': (after['main'] - before['main']) / seconds,
      'switches': max(after['threads'] - before['threads'], 0) / seconds,
      'cpu_per_minute': (after['cpu'] - before['cpu']) * 60.0 / seconds,
  }

def idle_seconds(environment):
  """How long each run is measured, from `SECONDS_VARIABLE`."""
  try:
    return max(float(environment.get(SECONDS_VARIABLE, '')), 1.0)
  except ValueError:
    return DEFAULT_SECONDS

def measure(shingle, seconds, sleep=time.sleep):
  """The `rates` of `shingle` over `seconds`, after settling."""
  sleep(SETTLE_SECONDS)
  before = sample(shingle.process.pid)
  sleep(seconds)
  after = sample(shingle.process.pid)
  return rates(before, after)

def report(results, label, measured):
  """Prints `measured` and checks its wake-ups."""
  print(f'INFO idle: {label}: {measured["wakes"]:.2f} main-thread wakes/s, '
        f'{measured["switches"]:.2f} switches/s over all threads, '
        f'{measured["cpu_per_minute"]:.3f} CPU s/min', flush=True)
  results.check(
      f'idle: {label} wakes at most {MAX_WAKES_PER_SECOND:g} times a '
      'second',
      measured['wakes'] <= MAX_WAKES_PER_SECOND,
      f'{measured["wakes"]:.2f} wakes/s')

def run_one(results, binary, wl_probe, label, backend, client, seconds):
  """Starts one Shingle, measures it idle and stops it."""
  shingle = checks.Shingle(binary, f'idle-{label.replace(" ", "-")}', {},
                           backend=backend)
  probe = None
  try:
    if client:
      probe = checks.Client(shingle, [wl_probe, PROBE, '--pattern'],
                            'wl_probe')
      view = xw.wait_for(lambda: shingle.view(PROBE), timeout=15)
      results.check(f'idle: {label}: the probe maps', view is not None,
                    checks.tail(probe.output()))
    report(results, label, measure(shingle, seconds))
  finally:
    if probe is not None:
      probe.stop()
    status = shingle.stop()
  results.check(f'idle: {label}: SIGTERM ends Shingle with status 0',
                status == 0, f'status {status}')

def idle_checks(results, binary, wl_probe, captures):
  """The group `idle`; see the module documentation."""
  del captures
  seconds = idle_seconds(os.environ)
  runs = (
      ('headless', ('--headless',), False),
      ('offscreen', ('--backend', 'offscreen'), False),
      ('offscreen with a window', ('--backend', 'offscreen'), True),
  )
  for label, backend, client in runs:
    run_one(results, binary, wl_probe, label, backend, client, seconds)

CHECKS = {'idle': idle_checks}

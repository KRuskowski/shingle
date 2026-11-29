"""Tests of power_checks.py's pure helpers."""

import os
import subprocess
import tempfile
import unittest

import power_checks

class Shot:
  """A capture whose pixel is a function of its position."""

  def __init__(self, pixel):
    self.pixel = pixel

def frame():
  """A power frame of five 112-pixel buttons at the default size, on a
  1280x720 output."""
  return {
      'panel': {'x': 304, 'y': 264, 'width': 672, 'height': 192},
      'buttons': [
          {'action': action, 'label': label, 'selected': index == 2,
           'rect': {'x': 328 + index * 128, 'y': 288, 'width': 112,
                    'height': 112}}
          for index, (action, label) in enumerate(
              zip(power_checks.ACTIONS, power_checks.LABELS))],
  }

class PowerChecksTest(unittest.TestCase):

  def test_labels_and_focus_come_from_the_trace(self):
    self.assertEqual(power_checks.labels(frame()), list(power_checks.LABELS))
    self.assertEqual(power_checks.selected(frame()), 2)
    self.assertIsNone(power_checks.selected(None))
    self.assertEqual(power_checks.labels(None), [])
    events = [{'event': 'frame', 'mode': 'power'}, {'event': 'frame'},
              {'event': 'power'}]
    self.assertEqual(power_checks.frames(events), events[:1])

  def test_the_gap_column_is_beside_the_middle_between_two_buttons(self):
    self.assertEqual(power_checks.gap_column(frame()), 576)
    self.assertIsNone(power_checks.gap_column(
        {'panel': frame()['panel'], 'buttons': frame()['buttons'][:1]}))

  def test_inner_profiles_cross_the_edges_where_nothing_is_drawn(self):
    geometry = {'x': 0, 'y': 0, 'width': 1280, 'height': 720}
    seen = []
    shot = Shot(lambda x, y: seen.append((x, y)) or (x, y, 0))
    across, down = power_checks.inner_profiles(shot, geometry, frame())
    self.assertEqual(len(across), 80)
    self.assertEqual(across[0], (600, 276, 0))
    self.assertEqual(down[0], (576, 320, 0))
    self.assertEqual(down[-1], (576, 399, 0))
    # A pattern that does not reach under the panel has no profile.
    small = {'x': 0, 'y': 0, 'width': 400, 'height': 300}
    self.assertIsNone(power_checks.inner_profiles(shot, small, frame()))

  def test_points_inside_buttons(self):
    button = frame()['buttons'][0]
    self.assertEqual(power_checks.centre(button['rect']), (384, 344))
    self.assertEqual(power_checks.fill_point(button), (338, 390))

  def test_the_config_points_every_action_but_log_out_at_the_recorder(self):
    with tempfile.TemporaryDirectory() as directory:
      bench = power_checks.Bench(directory)
      config = power_checks.power_config(bench, commands=[])
      power = config['power']
      self.assertEqual(sorted(power), ['confirm_seconds', 'lock', 'restart',
                                       'shutdown', 'suspend'])
      self.assertTrue(power['restart']['command'].endswith('record restart'))
      self.assertEqual(config['commands'], [])
      self.assertEqual(power_checks.power_config(bench, overrides=False)
                       ['power'], {'confirm_seconds': 1.5})

  def test_the_bench_records_and_its_fakes_shadow_systemctl(self):
    with tempfile.TemporaryDirectory() as directory:
      bench = power_checks.Bench(directory)
      environment = bench.environment()
      self.assertEqual(environment['SHINGLE_POWER_DRY_RUN'], '1')
      self.assertEqual(environment['XDG_SESSION_ID'], '')
      self.assertTrue(environment['PATH'].startswith(bench.bin + ':'))
      # The fakes by their absolute paths and with a harmless argument,
      # so that nothing here can reach the real ones.
      for name in ('record', 'systemctl', 'loginctl'):
        subprocess.run([os.path.join(bench.bin, name), 'probe'], check=True)
      self.assertEqual(bench.recorded(), ['probe'])
      self.assertEqual(bench.forbidden_runs(),
                       ['systemctl probe', 'loginctl probe'])
    self.assertEqual(power_checks.read_lines('/nonexistent'), [])

class FakeProbe:
  """A wl_probe's output."""

  def __init__(self, lines):
    self.lines = lines

  def output(self):
    return '\n'.join(self.lines)

class KeyboardTest(unittest.TestCase):
  """What the probe was told about the keyboard."""

  PROBE = FakeProbe([
      '{"event": "enter"}', '{"event": "modifiers", "depressed": 12}',
      '{"event": "key", "key": 30, "pressed": true}', 'not json',
      '{"event": "key", "key": 30, "pressed": false}',
      '{"event": "enter"}', '{"event": "modifiers", "depressed": 0}'])

  def test_presses(self):
    self.assertEqual(power_checks.probe_keys(self.PROBE.output()), [30])

  def test_keyboard_back(self):
    self.assertEqual(power_checks.keyboard_back(self.PROBE, 4), (True, 0))
    self.assertEqual(power_checks.keyboard_back(self.PROBE, 6), (False, 0))
    held = FakeProbe(self.PROBE.lines[:3])
    self.assertEqual(power_checks.keyboard_back(held, 1), (False, 12))
    self.assertEqual(power_checks.keyboard_back(FakeProbe([]), 0),
                     (False, None))

  def test_keys_in_time(self):
    self.assertTrue(power_checks.keys_in_time([0.01, 0.2]))
    self.assertFalse(power_checks.keys_in_time([0.01, None]))
    self.assertFalse(power_checks.keys_in_time([0.01, 0.9]))
    self.assertFalse(power_checks.keys_in_time([]))

if __name__ == '__main__':
  unittest.main()

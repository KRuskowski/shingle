"""Tests of idle_checks.py's pure helpers."""

import unittest

import idle_checks
import run

STATUS = """Name:\tshingle
State:\tS (sleeping)
voluntary_ctxt_switches:\t1234
nonvoluntary_ctxt_switches:\t56
"""

class IdleChecksTest(unittest.TestCase):

  def test_switches_come_from_the_status_text(self):
    self.assertEqual(idle_checks.parse_switches(STATUS), (1234, 56))
    self.assertEqual(idle_checks.parse_switches('Name:\tx\n'), (0, 0))

  def test_rates_are_per_second_and_cpu_per_minute(self):
    before = {'time': 10.0, 'main': 100, 'threads': 500, 'cpu': 1.0}
    after = {'time': 70.0, 'main': 160, 'threads': 800, 'cpu': 1.6}
    measured = idle_checks.rates(before, after)
    self.assertAlmostEqual(measured['wakes'], 1.0)
    self.assertAlmostEqual(measured['switches'], 5.0)
    self.assertAlmostEqual(measured['cpu_per_minute'], 0.6)

  def test_threads_that_ended_never_give_negative_switches(self):
    before = {'time': 0.0, 'main': 0, 'threads': 500, 'cpu': 0.0}
    after = {'time': 1.0, 'main': 0, 'threads': 400, 'cpu': 0.0}
    self.assertEqual(idle_checks.rates(before, after)['switches'], 0.0)

  def test_the_period_comes_from_the_environment(self):
    self.assertEqual(idle_checks.idle_seconds({}),
                     idle_checks.DEFAULT_SECONDS)
    self.assertEqual(
        idle_checks.idle_seconds({idle_checks.SECONDS_VARIABLE: '12'}), 12.0)
    self.assertEqual(
        idle_checks.idle_seconds({idle_checks.SECONDS_VARIABLE: '0'}), 1.0)
    self.assertEqual(
        idle_checks.idle_seconds({idle_checks.SECONDS_VARIABLE: 'x'}),
        idle_checks.DEFAULT_SECONDS)

  def test_the_measurement_settles_first_and_spans_the_period(self):
    slept = []

    class Process:
      pid = 1

    class Fake:
      process = Process()

    samples = iter([
        {'time': 0.0, 'main': 0, 'threads': 0, 'cpu': 0.0},
        {'time': 30.0, 'main': 30, 'threads': 60, 'cpu': 0.3},
    ])
    original = idle_checks.sample
    idle_checks.sample = lambda pid: next(samples)
    try:
      measured = idle_checks.measure(Fake(), 30.0, sleep=slept.append)
    finally:
      idle_checks.sample = original
    self.assertEqual(slept, [idle_checks.SETTLE_SECONDS, 30.0])
    self.assertAlmostEqual(measured['wakes'], 1.0)

  def test_the_group_is_known_to_the_runner(self):
    self.assertIn('idle', run.CHECK_GROUPS)
    self.assertEqual(set(idle_checks.CHECKS), set(idle_checks.GROUPS))

if __name__ == '__main__':
  unittest.main()

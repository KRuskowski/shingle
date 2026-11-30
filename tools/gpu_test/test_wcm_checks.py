"""Tests for the pure helpers of tools/gpu_test/wcm_checks.py."""

import unittest

import wcm_checks

class KeyNamesTest(unittest.TestCase):
  """What typing a search becomes."""

  def test_letters_digits_space_and_minus(self):
    self.assertEqual(wcm_checks.key_names('a 1-'),
                     ['KEY_A', 'KEY_SPACE', 'KEY_1', 'KEY_MINUS'])

  def test_other_characters_are_refused(self):
    with self.assertRaises(ValueError):
      wcm_checks.key_names('A')

class TraceTest(unittest.TestCase):
  """Reading WCM's trace."""

  def test_statuses_in_order(self):
    text = '\n'.join([
        '{"event": "status", "text": "Saved"}',
        'not json',
        '{"event": "saved", "path": "/x"}',
        '{"event": "status", "text": "Saved · Shingle reloaded it"}',
    ])
    events = wcm_checks.trace_events(text)
    self.assertEqual(wcm_checks.statuses(events),
                     ['Saved', 'Saved · Shingle reloaded it'])
    self.assertEqual(len(wcm_checks.events_named(events, 'saved')), 1)

class InnerGapTest(unittest.TestCase):
  """The inner gap of a written YAML file."""

  def test_found_only_under_tiling_gaps(self):
    text = ('scale:\n  inner: 3\ntiling:\n  minimum_extent: 50\n'
            '  gaps:\n    top: 0\n    inner: 12\n')
    self.assertEqual(wcm_checks.inner_gap(text), 12)
    self.assertIsNone(wcm_checks.inner_gap('tiling:\n  gaps: {}\n'))

class PluginListTest(unittest.TestCase):
  """The plugins list of a written YAML file."""

  def test_plugin_list_reads_the_yaml_list(self):
    text = 'tiling:\n  gaps: {}\nplugins:\n- expo\n- scale\nzoom:\n  speed: 1\n'
    self.assertEqual(wcm_checks.plugin_list(text), ['expo', 'scale'])
    self.assertIsNone(wcm_checks.plugin_list('tiling: {}\n'))
    self.assertEqual(len(wcm_checks.PAGES), 19)

if __name__ == '__main__':
  unittest.main()

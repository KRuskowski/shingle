"""Tests for clock_feed_checks.py's helpers and its feed server; nothing
here starts Shingle or the widget, and the server binds 127.0.0.1."""

import gzip
import os
import tempfile
import time
import unittest
import urllib.error
import urllib.request

import clock_feed_checks as feeds
import run

class FeedTextTest(unittest.TestCase):
  """The hand-written feeds and their expected days."""

  def test_google_feed_marks_its_days(self):
    text, days = feeds.google_feed(2026, 11)
    self.assertTrue(text.startswith('BEGIN:VCALENDAR\r\n'))
    self.assertIn('RECURRENCE-ID;VALUE=DATE:20261116', text)
    self.assertIn('EXDATE;VALUE=DATE:20261109', text)
    new_york = feeds.local_day(2026, 11, 8, 20, 0, 'America/New_York')[2]
    self.assertEqual(days, {2, 4, 17, new_york})
    _, changed = feeds.google_feed(2026, 11, changed=True)
    self.assertIn(20, changed)
    self.assertNotIn(4, changed)

  def test_outlook_feed_uses_windows_zones_and_cancels(self):
    text, days = feeds.outlook_feed(2026, 11)
    self.assertIn('TZID:W. Europe Standard Time', text)
    self.assertIn('STATUS:CANCELLED', text)
    self.assertIn(6, days)
    self.assertNotIn(14, days)

  def test_local_days_follow_the_zone(self):
    # 20:00 in New York is 01:00 UTC the next day; in UTC+1 or later the
    # next day, in UTC-5 the same day.
    os.environ['TZ'] = 'Europe/Berlin'
    try:
      time.tzset()
      self.assertEqual(
          feeds.local_day(2026, 11, 8, 20, 0, 'America/New_York'),
          (2026, 11, 9))
      os.environ['TZ'] = 'America/New_York'
      time.tzset()
      self.assertEqual(
          feeds.local_day(2026, 11, 8, 20, 0, 'America/New_York'),
          (2026, 11, 8))
    finally:
      del os.environ['TZ']
      time.tzset()

  def test_subscriptions_name_the_redirect(self):
    text = feeds.subscriptions_yaml(8080, '/g', '/o')
    self.assertIn('url: http://127.0.0.1:8080/g', text)
    self.assertIn('url: http://127.0.0.1:8080/redirect/o', text)
    alone = feeds.subscriptions_yaml(1, '/g', '/o', outlook=False)
    self.assertNotIn('/o\n', alone)

class HelperTest(unittest.TestCase):
  """Colours, frames, leaks and modes."""

  def test_colours(self):
    self.assertTrue(feeds.red(220, 4, 4))
    self.assertFalse(feeds.red(220, 220, 220))
    self.assertTrue(feeds.blue(4, 4, 220))
    self.assertFalse(feeds.blue(20, 230, 20))
    self.assertEqual(
        feeds.expected_colours({2, 6}, {6, 12}),
        {2: feeds.RED, 6: feeds.RED, 12: feeds.BLUE})
    frame = {'dots': [{'day': 2, 'color': feeds.RED}]}
    self.assertEqual(feeds.dot_colours(frame), {2: feeds.RED})

  def test_first_frame_and_feed_events(self):
    class Widget:
      def frames(self):
        return [{'events': [1]}, {'events': [2], 'reason': 'a'},
                {'events': [2], 'reason': 'b'}]
    self.assertEqual(feeds.first_frame(Widget(), 0, [2])['reason'], 'a')
    self.assertIsNone(feeds.first_frame(Widget(), 0, [3]))
    events = [{'event': 'feed', 'result': 'error'}, {'event': 'draw'},
              {'event': 'feed', 'result': 'fetched'}]
    self.assertEqual(len(feeds.feed_events(events)), 2)
    self.assertEqual(len(feeds.feed_events(events, 'error')), 1)

  def test_leaks_and_modes(self):
    self.assertEqual(feeds.leaks('GET /private-ab', ['private-ab', 'cd']),
                     ['private-ab'])
    with tempfile.TemporaryDirectory() as directory:
      path = os.path.join(directory, 'f')
      with open(path, 'w') as file:
        file.write('x')
      os.chmod(path, 0o600)
      self.assertTrue(feeds.private(path))
      os.chmod(path, 0o640)
      self.assertFalse(feeds.private(path))

  def test_the_group_is_registered(self):
    self.assertIn('clock-feeds', run.CHECK_GROUPS)
    self.assertEqual(feeds.GROUPS, ('clock-feeds',))

class ServerTest(unittest.TestCase):
  """The feed server's ETags, gzip and redirect."""

  def setUp(self):
    self.server = feeds.FeedServer()
    self.base = f'http://127.0.0.1:{self.server.port}'
    # urllib would use a proxy from the environment otherwise.
    self.opener = urllib.request.build_opener(
        urllib.request.ProxyHandler({}))

  def tearDown(self):
    self.server.stop()

  def get(self, path, headers=None):
    request = urllib.request.Request(self.base + path, headers=headers or {})
    try:
      with self.opener.open(request, timeout=5) as response:
        return response.status, dict(response.headers), response.read()
    except urllib.error.HTTPError as error:
      return error.code, dict(error.headers), b''

  def test_etags_gzip_and_redirects(self):
    self.server.serve('/a.ics', 'BEGIN:VCALENDAR\r\n')
    self.server.serve('/b.ics', 'BEGIN:VCALENDAR\r\nB\r\n', gzipped=True)
    status, headers, body = self.get('/a.ics')
    self.assertEqual((status, body), (200, b'BEGIN:VCALENDAR\r\n'))
    status, _, _ = self.get('/a.ics', {'If-None-Match': headers['ETag']})
    self.assertEqual(status, 304)
    status, headers, body = self.get('/b.ics', {'Accept-Encoding': 'gzip'})
    self.assertEqual(headers.get('Content-Encoding'), 'gzip')
    self.assertEqual(gzip.decompress(body), b'BEGIN:VCALENDAR\r\nB\r\n')
    # urllib follows the redirect itself.
    status, _, body = self.get('/redirect/a.ics')
    self.assertEqual((status, body), (200, b'BEGIN:VCALENDAR\r\n'))
    self.assertEqual(self.get('/missing')[0], 404)
    statuses = [request.get('status') for request in self.server.seen()]
    self.assertEqual(statuses, [200, 304, 200, 302, 200, 404])

if __name__ == '__main__':
  unittest.main()

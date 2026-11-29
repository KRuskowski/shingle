"""Real-client checks of shingle-clock's calendar subscriptions.

docs/design/clock-widget.md, "Subscriptions". The group `clock-feeds`
runs inside run.py's namespace, whose network namespace has no route
anywhere: the loopback interface is brought up and a small HTTP server
on 127.0.0.1 serves two hand-written feeds, one shaped like Google's
export (TZID with VTIMEZONE, RRULE with EXDATE and a RECURRENCE-ID
override, all-day events) and one like Outlook's (Windows zone names, a
cancelled meeting), served gzipped behind a redirect. Nothing contacts
Google or Microsoft. The widget runs on offscreen Shingle with
`--allow-loopback-http`, `refresh_minutes: 1` and its own config and
cache directories:

- a calendars.yaml of mode 0644 is refused with the chmod advice, and
  nothing is fetched;
- after `chmod 600` the change is seen, both feeds are fetched (the
  redirect followed, gzip used) and their days get dots in their
  colours, in the trace and in a capture;
- a changed feed shows within the refresh interval, and the unchanged
  one is asked for conditionally and answered 304;
- the cache holds both under hashed names, mode 0600 in a 0700
  directory; with the server gone a new widget shows the cached dots at
  once and backs off a minute; a subscription taken out of the file
  loses its dots and its cache;
- no log, trace or file name holds a subscription's secret path.

Signals go through `run.signal_checked`, via checks.py's helpers.
"""

import datetime
import gzip
import hashlib
import http.server
import json
import os
import secrets
import stat
import subprocess
import threading
import time
import zoneinfo

import checks
import clock_checks
import launcher_checks

xw = checks.xw
GROUPS = ('clock-feeds',)
FILES = '/tmp/clock-feed-files'
MARGINS = {'top': 60, 'left': 60}
SIZE = 120
RED = [1.0, 0.0, 0.0, 1.0]
BLUE = [0.0, 0.0, 1.0, 1.0]
# How long a refresh may take beyond its minute.
REFRESH_SLACK = 20

def local_day(year, month, day, hour, minute, zone):
  """The local (year, month, day) of a wall time in IANA `zone`."""
  moment = datetime.datetime(year, month, day, hour, minute,
                             tzinfo=zoneinfo.ZoneInfo(zone))
  local = moment.astimezone()
  return local.year, local.month, local.day

def stamp(year, month, day):
  """YYYYMMDD."""
  return f'{year:04}{month:02}{day:02}'

def google_feed(year, month, changed=False):
  """A feed shaped like Google's export; returns (text, local days of
  `month`). Changed, the all-day event moves from the 4th to the 20th."""
  ym = (year, month)
  first_all_day = 20 if changed else 4
  events = [
      # An all-day event.
      'BEGIN:VEVENT\r\n'
      f'DTSTART;VALUE=DATE:{stamp(*ym, first_all_day)}\r\n'
      f'DTEND;VALUE=DATE:{stamp(*ym, first_all_day + 1)}\r\n'
      'UID:all-day@google.com\r\nSUMMARY:All day\r\nSTATUS:CONFIRMED\r\n'
      'END:VEVENT\r\n',
      # 20:00 in New York, the next day in Europe.
      'BEGIN:VEVENT\r\n'
      f'DTSTART;TZID=America/New_York:{stamp(*ym, 8)}T200000\r\n'
      f'DTEND;TZID=America/New_York:{stamp(*ym, 8)}T210000\r\n'
      'UID:new-york@google.com\r\nSUMMARY:New York\r\nEND:VEVENT\r\n',
      # Weekly from the 2nd, three times; the 9th excluded and the 16th
      # moved to the 17th.
      'BEGIN:VEVENT\r\n'
      f'DTSTART;VALUE=DATE:{stamp(*ym, 2)}\r\n'
      'RRULE:FREQ=WEEKLY;COUNT=3\r\n'
      f'EXDATE;VALUE=DATE:{stamp(*ym, 9)}\r\n'
      'UID:weekly@google.com\r\nSUMMARY:Weekly\r\nEND:VEVENT\r\n',
      'BEGIN:VEVENT\r\n'
      f'RECURRENCE-ID;VALUE=DATE:{stamp(*ym, 16)}\r\n'
      f'DTSTART;VALUE=DATE:{stamp(*ym, 17)}\r\n'
      'UID:weekly@google.com\r\nSUMMARY:Weekly (moved)\r\nEND:VEVENT\r\n',
  ]
  text = ('BEGIN:VCALENDAR\r\nPRODID:-//Google Inc//Google Calendar '
          '70.9054//EN\r\nVERSION:2.0\r\nCALSCALE:GREGORIAN\r\n'
          'METHOD:PUBLISH\r\nX-WR-TIMEZONE:Europe/Berlin\r\n'
          'BEGIN:VTIMEZONE\r\nTZID:America/New_York\r\n'
          'X-LIC-LOCATION:America/New_York\r\nBEGIN:STANDARD\r\n'
          'TZOFFSETFROM:-0400\r\nTZOFFSETTO:-0500\r\n'
          'DTSTART:19701101T020000\r\n'
          'RRULE:FREQ=YEARLY;BYMONTH=11;BYDAY=1SU\r\nEND:STANDARD\r\n'
          'BEGIN:DAYLIGHT\r\nTZOFFSETFROM:-0500\r\nTZOFFSETTO:-0400\r\n'
          'DTSTART:19700308T020000\r\n'
          'RRULE:FREQ=YEARLY;BYMONTH=3;BYDAY=2SU\r\nEND:DAYLIGHT\r\n'
          'END:VTIMEZONE\r\n' + ''.join(events) + 'END:VCALENDAR\r\n')
  days = {first_all_day, 2, 17}
  new_york = local_day(year, month, 8, 20, 0, 'America/New_York')
  if new_york[:2] == ym:
    days.add(new_york[2])
  return text, days

def outlook_feed(year, month):
  """A feed shaped like Outlook's export; returns (text, local days)."""
  ym = (year, month)
  zone = 'W. Europe Standard Time'
  text = (
      'BEGIN:VCALENDAR\r\nMETHOD:PUBLISH\r\n'
      'PRODID:Microsoft Exchange Server 2010\r\nVERSION:2.0\r\n'
      f'BEGIN:VTIMEZONE\r\nTZID:{zone}\r\nBEGIN:STANDARD\r\n'
      'DTSTART:16010101T030000\r\nTZOFFSETFROM:+0200\r\n'
      'TZOFFSETTO:+0100\r\n'
      'RRULE:FREQ=YEARLY;INTERVAL=1;BYDAY=-1SU;BYMONTH=10\r\n'
      'END:STANDARD\r\nBEGIN:DAYLIGHT\r\nDTSTART:16010101T020000\r\n'
      'TZOFFSETFROM:+0100\r\nTZOFFSETTO:+0200\r\n'
      'RRULE:FREQ=YEARLY;INTERVAL=1;BYDAY=-1SU;BYMONTH=3\r\n'
      'END:DAYLIGHT\r\nEND:VTIMEZONE\r\n'
      'BEGIN:VEVENT\r\nUID:040000008200E00074C5B7101A82E0080000000012\r\n'
      'SUMMARY;LANGUAGE=en-GB:Review\r\n'
      f'DTSTART;TZID={zone}:{stamp(*ym, 12)}T100000\r\n'
      f'DTEND;TZID={zone}:{stamp(*ym, 12)}T110000\r\n'
      'STATUS:CONFIRMED\r\nX-MICROSOFT-CDO-BUSYSTATUS:BUSY\r\n'
      'END:VEVENT\r\n'
      'BEGIN:VEVENT\r\nUID:040000008200E00074C5B7101A82E0080000000014\r\n'
      'SUMMARY;LANGUAGE=en-GB:Canceled: Lunch\r\n'
      f'DTSTART;TZID="{zone}":{stamp(*ym, 14)}T120000\r\n'
      f'DTEND;TZID="{zone}":{stamp(*ym, 14)}T130000\r\n'
      'STATUS:CANCELLED\r\nEND:VEVENT\r\n'
      'BEGIN:VEVENT\r\nUID:040000008200E00074C5B7101A82E0080000000006\r\n'
      'SUMMARY;LANGUAGE=en-GB:Holiday\r\n'
      f'DTSTART;VALUE=DATE:{stamp(*ym, 6)}\r\n'
      f'DTEND;VALUE=DATE:{stamp(*ym, 7)}\r\n'
      'X-MICROSOFT-CDO-ALLDAYEVENT:TRUE\r\nEND:VEVENT\r\n'
      'END:VCALENDAR\r\n')
  days = {6}
  review = local_day(year, month, 12, 10, 0, 'Europe/Berlin')
  if review[:2] == ym:
    days.add(review[2])
  return text, days

def subscriptions_yaml(port, google_path, outlook_path, outlook=True):
  """calendars.yaml for the two feeds; the Outlook one through the
  redirect."""
  text = (f'- name: Google-shaped\n'
          f'  url: http://127.0.0.1:{port}{google_path}\n'
          f'  color: "#FF0000"\n')
  if outlook:
    text += (f'- name: Outlook-shaped\n'
             f'  url: http://127.0.0.1:{port}/redirect{outlook_path}\n'
             f'  color: [0, 0, 1, 1]\n')
  return text

def red(r, g, b):
  """A dot of the red subscription over the dark background."""
  return r > 150 and g < 80 and b < 80

def blue(r, g, b):
  """A dot of the blue subscription."""
  return b > 150 and r < 80 and g < 80

def dot_colours(frame):
  """{day: colour} of a draw event's dots."""
  return {dot['day']: dot['color'] for dot in frame.get('dots', [])}

def expected_colours(google_days, outlook_days):
  """{day: colour}: the first subscription's colour wins a shared day."""
  colours = {day: BLUE for day in outlook_days}
  colours.update({day: RED for day in google_days})
  return colours

def leaks(text, secret_parts):
  """The `secret_parts` that occur in `text`."""
  return [part for part in secret_parts if part in text]

def private(path):
  """Whether `path` has no permissions for group or others."""
  return stat.S_IMODE(os.stat(path).st_mode) & 0o077 == 0

class FeedServer:
  """An HTTP server on 127.0.0.1 with ETags, gzip and a redirect; it
  records every request."""

  def __init__(self):
    self.routes = {}
    self.gzipped = set()
    self.requests = []
    self.lock = threading.Lock()
    server = self

    class Handler(http.server.BaseHTTPRequestHandler):
      """Serves `server.routes`."""

      def do_GET(self):  # noqa: N802 (http.server's name)
        """One GET."""
        with server.lock:
          server.requests.append({
              'path': self.path,
              'if_none_match': self.headers.get('If-None-Match'),
              'accept_encoding': self.headers.get('Accept-Encoding', ''),
          })
          if self.path.startswith('/redirect/'):
            self.send_response(302)
            self.send_header('Location', self.path[len('/redirect'):])
            self.send_header('Content-Length', '0')
            self.end_headers()
            server.requests[-1]['status'] = 302
            return
          body = server.routes.get(self.path)
          gzipped = self.path in server.gzipped
        if body is None:
          self.send_response(404)
          self.send_header('Content-Length', '0')
          self.end_headers()
          server.requests[-1]['status'] = 404
          return
        etag = '"' + hashlib.sha256(body).hexdigest()[:16] + '"'
        if self.headers.get('If-None-Match') == etag:
          self.send_response(304)
          self.send_header('ETag', etag)
          self.end_headers()
          server.requests[-1]['status'] = 304
          return
        encoded = body
        use_gzip = gzipped and 'gzip' in self.headers.get(
            'Accept-Encoding', '')
        if use_gzip:
          encoded = gzip.compress(body)
        self.send_response(200)
        self.send_header('Content-Type', 'text/calendar; charset=utf-8')
        self.send_header('ETag', etag)
        if use_gzip:
          self.send_header('Content-Encoding', 'gzip')
        self.send_header('Content-Length', str(len(encoded)))
        self.end_headers()
        self.wfile.write(encoded)
        server.requests[-1]['status'] = 200
        server.requests[-1]['gzip'] = use_gzip

      def log_message(self, *arguments):
        """Quiet."""

    self.httpd = http.server.ThreadingHTTPServer(('127.0.0.1', 0), Handler)
    self.port = self.httpd.server_address[1]
    self.thread = threading.Thread(target=self.httpd.serve_forever,
                                   daemon=True)
    self.thread.start()

  def serve(self, path, text, gzipped=False):
    """Serves `text` at `path`."""
    with self.lock:
      self.routes[path] = text.encode()
      if gzipped:
        self.gzipped.add(path)

  def seen(self):
    """The requests so far."""
    with self.lock:
      return list(self.requests)

  def stop(self):
    """Stops serving; connections are refused from then on."""
    self.httpd.shutdown()
    self.httpd.server_close()

def loopback_up():
  """Brings up the network namespace's loopback interface; returns an
  error text or None."""
  try:
    subprocess.run(['ip', 'link', 'set', 'lo', 'up'], check=True,
                   capture_output=True, timeout=10)
  except (OSError, subprocess.SubprocessError) as error:
    return str(error)
  return None

def first_frame(widget, start, events):
  """The first draw from index `start` on that shows `events`, or None."""
  return next((frame for frame in widget.frames()[start:]
               if frame['events'] == events), None)

def feed_events(events, result=None):
  """The `feed` trace events, optionally of one result."""
  return [event for event in events if event.get('event') == 'feed'
          and (result is None or event.get('result') == result)]

def clock_feed_checks(results, binary, wl_probe, captures):
  """The group `clock-feeds`; see the module documentation."""
  del wl_probe
  clock = os.environ.get(clock_checks.CLOCK_VARIABLE) or os.path.abspath(
      'target/debug/shingle-clock')
  if not os.access(clock, os.X_OK):
    results.check('clock-feeds: the shingle-clock binary exists', False,
                  clock)
    return
  problem = loopback_up()
  if problem:
    results.check('clock-feeds: the loopback interface comes up', False,
                  problem)
    return
  os.makedirs(FILES, exist_ok=True)
  server = FeedServer()
  now = time.localtime()
  year, month = now.tm_year, now.tm_mon
  token = secrets.token_hex(12)
  google_path = f'/calendar/ical/private-{token}/basic.ics'
  outlook_path = f'/owa/calendar/{token}/reachcalendar.ics'
  secret_parts = [f'private-{token}', token]
  google_text, google_days = google_feed(year, month)
  outlook_text, outlook_days = outlook_feed(year, month)
  server.serve(google_path, google_text)
  server.serve(outlook_path, outlook_text, gzipped=True)
  config_home = os.path.join(FILES, 'config')
  cache_home = os.path.join(FILES, 'cache')
  subscriptions = os.path.join(config_home, 'shingle', 'calendars.yaml')
  launcher_checks.write_file(subscriptions, subscriptions_yaml(
      server.port, google_path, outlook_path))
  os.chmod(subscriptions, 0o644)
  config_path = os.path.join(FILES, 'clock.yaml')
  launcher_checks.write_file(config_path, json.dumps({'clock_widget': {
      'anchor': 'top-left', 'margins': MARGINS, 'size': SIZE,
      'color': clock_checks.GREEN, 'refresh_minutes': 1,
      'calendar_file': os.path.join(FILES, 'none.ics')}}))
  environment = {'XDG_CONFIG_HOME': config_home,
                 'XDG_CACHE_HOME': cache_home}
  arguments = [clock, '--trace', '--allow-loopback-http', '--config',
               config_path]
  shingle = checks.Shingle(binary, 'clock-feeds', dict(checks.BASE_CONFIG))
  logs = []
  try:
    client = checks.Client(shingle, arguments, 'feeds-clock',
                           extra_environment=environment)
    widget = clock_checks.Widget(client.log_path)
    try:
      _refused_then_fetched(results, shingle, widget, server, subscriptions,
                            google_days, outlook_days, captures)
      _refresh(results, widget, server, google_path, outlook_path, year,
               month)
    finally:
      client.stop()
      logs.append(client.output())
    google_days = google_feed(year, month, changed=True)[1]
    _cache(results, cache_home, secret_parts)
    server.stop()
    _offline(results, shingle, arguments, environment, subscriptions,
             server, google_path, outlook_path, google_days, outlook_days,
             cache_home, logs)
  finally:
    status = shingle.stop()
  logs.append(shingle.log_text())
  found = sorted({part for log in logs for part in leaks(log, secret_parts)})
  results.check(
      'clock-feeds: no log or trace holds a subscription\'s secret path',
      not found and any('calendar' in log for log in logs),
      f'leaked {found}' if found else f'{sum(map(len, logs))} bytes read')
  results.check('clock-feeds: Shingle ends with status 0', status == 0,
                f'status {status}')

def _refused_then_fetched(results, shingle, widget, server, subscriptions,
                          google_days, outlook_days, captures):
  """Mode 0644 is refused; after chmod 600 both feeds show."""
  frames = widget.wait_frames(1)
  refused = xw.wait_for(
      lambda: 'chmod 600' in widget.text() or None, timeout=10)
  time.sleep(1)
  frame = frames[-1] if frames else None
  results.check(
      'clock-feeds: a calendars.yaml readable by others is refused with '
      'the chmod advice, and nothing is fetched',
      refused and frame is not None and frame['events'] == []
      and not server.seen(),
      f'{checks.tail(widget.text(), 3)}; {len(server.seen())} requests')
  drawn = len(widget.frames())
  os.chmod(subscriptions, 0o600)
  expected = sorted(google_days | outlook_days)
  shown = xw.wait_for(lambda: first_frame(widget, drawn, expected),
                      timeout=20)
  last = widget.last()
  results.check(
      'clock-feeds: after chmod 600 both feeds are fetched and their days '
      'get dots',
      shown is not None,
      json.dumps({'expected': expected,
                  'shown': last and last['events'],
                  'feeds': feed_events(widget.events())}))
  if shown is None:
    return
  want = expected_colours(google_days, outlook_days)
  got = dot_colours(shown)
  results.check(
      'clock-feeds: each feed\'s dots have its colour',
      {int(day): colour for day, colour in got.items()} == want,
      json.dumps({'want': want, 'got': got}))
  seen = server.seen()
  redirected = any(request['path'].startswith('/redirect/')
                   and request.get('status') == 302 for request in seen)
  gzipped = any(request.get('gzip') for request in seen)
  results.check(
      'clock-feeds: the Outlook feed\'s redirect is followed and it comes '
      'gzipped',
      redirected and gzipped,
      json.dumps([{key: request.get(key) for key in ('status', 'gzip')}
                  for request in seen]))
  shot = captures.settled(
      shingle, lambda shot: shot.matching(red)[0] > 0
      and shot.matching(blue)[0] > 0, stable=True)
  clock_checks.save(captures, shot, 'clock-feeds')
  misses = []
  for dot in shown['dots']:
    x = MARGINS['left'] + dot['x']
    y = MARGINS['top'] + dot['y']
    radius = max(2, dot['radius'])
    area = {'x': int(x - radius), 'y': int(y - radius),
            'width': int(2 * radius + 1), 'height': int(2 * radius + 1)}
    colour = red if want.get(dot['day']) == RED else blue
    if shot is None or not shot.matching(colour, area)[0]:
      misses.append(dot['day'])
  results.check(
      'clock-feeds: in the capture each dot shows in its feed\'s colour',
      shot is not None and not misses, f'missing {misses}')

def _refresh(results, widget, server, google_path, outlook_path, year,
             month):
  """A changed feed shows within a refresh; the unchanged one is 304."""
  text, google_days = google_feed(year, month, changed=True)
  outlook_days = outlook_feed(year, month)[1]
  before = len(server.seen())
  drawn = len(widget.frames())
  server.serve(google_path, text)
  expected = sorted(google_days | outlook_days)
  started = time.monotonic()
  shown = xw.wait_for(lambda: first_frame(widget, drawn, expected),
                      timeout=60 + REFRESH_SLACK)
  took = time.monotonic() - started
  last = widget.last()
  results.check(
      'clock-feeds: a changed feed redraws its dots within the refresh '
      'interval',
      shown is not None and shown['reason'] == 'subscriptions',
      json.dumps({'expected': expected, 'shown': last and last['events'],
                  'reason': last and last['reason'],
                  'after': round(took, 1)}))
  # Let the second feed's refresh finish too.
  time.sleep(3)
  later = server.seen()[before:]
  conditional = [request for request in later
                 if request['path'] == outlook_path]
  results.check(
      'clock-feeds: the unchanged feed is asked for with If-None-Match and '
      'answered 304',
      any(request['if_none_match'] and request.get('status') == 304
          for request in conditional),
      json.dumps([{key: request.get(key) for key in
                   ('if_none_match', 'status')} for request in conditional]))

def _cache(results, cache_home, secret_parts):
  """Both feeds are cached privately under hashed names."""
  directory = os.path.join(cache_home, 'shingle', 'calendars')
  try:
    names = sorted(os.listdir(directory))
  except OSError as error:
    results.check('clock-feeds: the feeds are cached', False, str(error))
    return
  leaked = [name for name in names if leaks(name, secret_parts)]
  results.check(
      'clock-feeds: both feeds are cached, mode 0600 in a 0700 directory, '
      'under hashed names',
      len([name for name in names if name.endswith('.ics')]) == 2
      and private(directory)
      and all(private(os.path.join(directory, name)) for name in names)
      and not leaked,
      json.dumps({'names': names,
                  'modes': [oct(stat.S_IMODE(os.stat(
                      os.path.join(directory, name)).st_mode))
                            for name in names]}))

def _offline(results, shingle, arguments, environment, subscriptions,
             server, google_path, outlook_path, google_days, outlook_days,
             cache_home, logs):
  """With the server gone a new widget starts from the cache and backs
  off; a dropped subscription loses its dots and cache."""
  client = checks.Client(shingle, arguments, 'offline-clock',
                         extra_environment=environment)
  widget = clock_checks.Widget(client.log_path)
  try:
    expected = sorted(google_days | outlook_days)
    frames = widget.wait_frames(1)
    first = frames[0] if frames else None
    results.check(
        'clock-feeds: offline, a new widget shows the cached dots from its '
        'first frame',
        first is not None and first['events'] == expected,
        json.dumps({'expected': expected,
                    'first': first and first['events']}))
    errors = xw.wait_for(
        lambda: (lambda found: found if len(found) >= 2 else None)(
            feed_events(widget.events(), 'error')), timeout=90)
    results.check(
        'clock-feeds: a failed fetch keeps the copy and tries again after '
        'a minute',
        errors is not None
        and all(event['next_in'] == 60 for event in errors[:2])
        and 'cached copy stays' in widget.text(),
        json.dumps(errors or feed_events(widget.events())))
    drawn = len(widget.frames())
    text = subscriptions_yaml(server.port, google_path, outlook_path,
                              outlook=False)
    temporary = subscriptions + '.new'
    launcher_checks.write_file(temporary, text)
    os.chmod(temporary, 0o600)
    os.rename(temporary, subscriptions)
    expected = sorted(google_days)
    shown = xw.wait_for(lambda: first_frame(widget, drawn, expected),
                        timeout=20)
    directory = os.path.join(cache_home, 'shingle', 'calendars')
    cached = [name for name in os.listdir(directory)
              if name.endswith('.ics')]
    results.check(
        'clock-feeds: a subscription taken out of the file loses its dots '
        'and its cache',
        shown is not None and len(cached) == 1,
        json.dumps({'expected': expected,
                    'shown': widget.last() and widget.last()['events'],
                    'cached': cached}))
  finally:
    client.stop()
    logs.append(client.output())

CHECKS = {'clock-feeds': clock_feed_checks}

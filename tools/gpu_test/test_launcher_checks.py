"""Tests for launcher_checks.py's helpers; nothing here starts a process."""

import unittest

import launcher_checks

FRAME = {
    'event': 'frame', 'query': 'al', 'category': 'All',
    'categories': [{'title': 'Favourites', 'count': 0,
                    'rect': {'x': 10, 'y': 20, 'width': 100, 'height': 30}}],
    'rows': [{'id': 'alpha.desktop', 'name': 'Alpha Probe',
              'favourite': False, 'selected': True,
              'rect': {'x': 200, 'y': 20, 'width': 300, 'height': 40}}],
    'menu': [{'label': 'Hide',
              'rect': {'x': 5, 'y': 6, 'width': 10, 'height': 4}}],
}

class LauncherChecksTest(unittest.TestCase):

  def test_trace_lines_are_read_in_order(self):
    text = ('shingle-launcher: first frame after 41.5 ms on llvmpipe\n'
            '{"event": "frame", "query": ""}\nnot json {\n[1, 2]\n'
            '{"event": "launch", "pid": 7}\n{"event": "frame", "query": "a"}\n')
    events = launcher_checks.trace_events(text)
    self.assertEqual([event['event'] for event in events],
                     ['frame', 'launch', 'frame'])
    self.assertEqual(launcher_checks.last_frame(events)['query'], 'a')
    self.assertIsNone(launcher_checks.last_frame([]))
    self.assertEqual(launcher_checks.first_frame_ms(text), 41.5)
    self.assertIsNone(launcher_checks.first_frame_ms('nothing'))

  def test_rows_categories_and_menu_items_are_found_by_name(self):
    self.assertEqual(launcher_checks.row(FRAME, 'Alpha Probe')['id'],
                     'alpha.desktop')
    self.assertIsNone(launcher_checks.row(FRAME, 'Beta'))
    self.assertIsNone(launcher_checks.row(None, 'Beta'))
    self.assertEqual(launcher_checks.category(FRAME, 'Favourites')['count'],
                     0)
    self.assertIsNotNone(launcher_checks.menu_item(FRAME, 'Hide'))
    self.assertIsNone(launcher_checks.menu_item({'menu': None}, 'Hide'))
    self.assertEqual(
        launcher_checks.centre(FRAME['rows'][0]['rect']), (350, 40))

  def test_desktop_entries_and_summaries(self):
    text = launcher_checks.desktop_entry('A', '/x/wl_probe a', 'Utility;')
    self.assertIn('Type=Application\n', text)
    self.assertIn('Exec=/x/wl_probe a\n', text)
    self.assertEqual(launcher_checks.summary([]), 'none')
    self.assertEqual(launcher_checks.summary([30.0, 10.0, 20.0]),
                     'median 20.0 ms, 10.0-30.0 ms')

  def test_desktop_entries_carry_icons_and_actions(self):
    text = launcher_checks.desktop_entry(
        'A', 'a', 'Utility;', 'a-icon',
        (('two', 'Second', 'a --two', 'two-icon'), ('three', 'Third', 'b',
                                                    None)))
    self.assertIn('Icon=a-icon\nActions=two;three;\n', text)
    self.assertIn('\n[Desktop Action two]\nName=Second\nExec=a --two\n'
                  'Icon=two-icon\n', text)
    self.assertTrue(text.endswith('[Desktop Action three]\nName=Third\n'
                                  'Exec=b\n'))

  def test_png_and_svg_fixtures(self):
    data = launcher_checks.png(3, 2, (1, 2, 3, 4))
    self.assertTrue(data.startswith(b'\x89PNG\r\n\x1a\n'))
    width, height = launcher_checks.struct.unpack('>II', data[16:24])
    self.assertEqual((width, height), (3, 2))
    self.assertIn('fill="#ffff00"', launcher_checks.svg((255, 255, 0, 255)))

  def test_device_rectangles_round_their_edges(self):
    rect = {'x': 260, 'y': 120, 'width': 760, 'height': 480}
    self.assertEqual(launcher_checks.device_rect(rect, 1.5),
                     (390, 180, 1140, 720))
    odd = {'x': 0.5, 'y': 1, 'width': 1, 'height': 1}
    self.assertEqual(launcher_checks.device_rect(odd, 1.0), (1, 1, 1, 1))
    self.assertEqual(launcher_checks.round_half_up(2.5), 3)

  def test_captures_are_compared_and_measured(self):
    Capture = launcher_checks.xw.Capture
    shot = Capture(3, 2, bytes([0, 0, 0, 255, 255, 0, 255, 255, 0,
                                0, 0, 0, 255, 255, 0, 10, 10, 10]))
    image = Capture(2, 1, bytes([255, 255, 0, 255, 255, 0]))
    self.assertEqual(launcher_checks.mismatches(shot, image, (1, 0, 2, 1)),
                     (0, 0))
    self.assertEqual(launcher_checks.mismatches(shot, image, (0, 0, 2, 1)),
                     (1, 1))
    self.assertEqual(launcher_checks.mismatches(shot, image, (0, 0, 3, 1)),
                     (3, 3))
    near = Capture(1, 1, bytes([255, 255, 20]))
    self.assertEqual(launcher_checks.mismatches(near, Capture(
        1, 1, bytes([255, 255, 0])), (0, 0, 1, 1)), (1, 0))
    self.assertTrue(launcher_checks.same_drawing((2, 0), 1000))
    self.assertFalse(launcher_checks.same_drawing((3, 0), 1000))
    self.assertFalse(launcher_checks.same_drawing((1, 1), 1000))
    self.assertEqual(launcher_checks.colour_box(shot, (0, 0, 3, 2), 'yellow'),
                     (2, 2))
    self.assertIsNone(launcher_checks.colour_box(shot, (0, 0, 3, 2), 'red'))
    frame = {'rows': [{'name': 'A', 'icon': {
        'rect': {'x': 1, 'y': 0, 'width': 2, 'height': 1}}},
                      {'name': 'B', 'icon': None}]}
    self.assertEqual(launcher_checks.icon_colours(shot, frame, ['A', 'B']),
                     {'A': 'yellow', 'B': None})

  def test_the_minimal_style_is_measured(self):
    Capture = launcher_checks.xw.Capture
    self.assertEqual(launcher_checks.steepest([(0, 0, 0), (10, 0, 0),
                                               (12, 50, 0)]), 50)
    self.assertEqual(launcher_checks.steepest([(1, 2, 3)]), 0)
    # A 4x4 capture: a white top-left pixel, the rest black.
    pixels = bytearray(4 * 4 * 3)
    pixels[0:3] = b'\xff\xff\xff'
    shot = Capture(4, 4, bytes(pixels))
    self.assertEqual(launcher_checks.bright_pixels(
        shot, {'x': 0, 'y': 0, 'width': 2, 'height': 2}), 1)
    self.assertEqual(launcher_checks.bright_pixels(
        shot, {'x': 1, 'y': 1, 'width': 2, 'height': 2}), 0)
    self.assertEqual(launcher_checks.outline_level(
        shot, {'x': 0, 'y': 1, 'width': 4, 'height': 2}), 0)
    geometry = {'x': 0, 'y': 0, 'width': 200, 'height': 200}
    self.assertIsNone(launcher_checks.edge_profiles(
        Capture(200, 200, bytes(200 * 200 * 3)), geometry,
        {'x': 0, 'y': 0}))
    across, down = launcher_checks.edge_profiles(
        Capture(200, 200, bytes(200 * 200 * 3)), geometry,
        {'x': 60, 'y': 60})
    self.assertEqual(len(across), 2 * launcher_checks.EDGE_SPAN)
    self.assertEqual(len(down), 2 * launcher_checks.EDGE_SPAN)
    png = launcher_checks.rgb_png(shot)
    self.assertTrue(png.startswith(b'\x89PNG\r\n\x1a\n'))
    self.assertEqual(launcher_checks.struct.unpack('>II', png[16:24]),
                     (4, 4))

  def test_the_panel_inside_is_measured_apart_from_the_outside(self):
    Capture = launcher_checks.xw.Capture
    shot = Capture(400, 400, bytes(400 * 400 * 3))
    geometry = {'x': 0, 'y': 0, 'width': 400, 'height': 400}
    across, down = launcher_checks.inner_profiles(
        shot, geometry, {'x': 50, 'y': 50, 'width': 300, 'height': 300})
    self.assertEqual(len(across), 2 * launcher_checks.EDGE_SPAN)
    self.assertEqual(len(down), 2 * launcher_checks.EDGE_SPAN)
    self.assertIsNone(launcher_checks.inner_profiles(
        shot, geometry, {'x': 180, 'y': 50, 'width': 100, 'height': 300}))
    self.assertTrue(launcher_checks.near((10, 20, 30), (12, 18, 30)))
    self.assertFalse(launcher_checks.near((10, 20, 30), (13, 20, 30)))
    self.assertFalse(launcher_checks.near(None, (1, 2, 3)))

  def test_frames_tell_the_backdrop_and_logs_their_lines(self):
    self.assertTrue(launcher_checks.faded_in({'query': ''}))
    self.assertTrue(launcher_checks.faded_in(
        {'backdrop': {'source': 'blur', 'opacity': 1.0}}))
    self.assertFalse(launcher_checks.faded_in(
        {'backdrop': {'source': 'blur', 'opacity': 0.5}}))
    self.assertFalse(launcher_checks.faded_in({'backdrop': None}))
    self.assertFalse(launcher_checks.faded_in(
        {'backdrop': {'source': 'veil', 'opacity': 1.0}}))
    text = ('shingle-launcher: GPU ready after 31.5 ms\n{"event": "frame"}\n'
            'shingle-launcher: capture of 1 output(s) ready after 25.0 ms\n')
    self.assertEqual(launcher_checks.first_frame_ms(text, 'GPU ready after'),
                     31.5)
    self.assertEqual(
        launcher_checks.first_frame_ms(text, 'output(s) ready after'), 25.0)
    self.assertEqual(launcher_checks.log_tail(text),
                     'shingle-launcher: GPU ready after 31.5 ms | '
                     'shingle-launcher: capture of 1 output(s) ready after '
                     '25.0 ms')
    config = launcher_checks.launcher_config('minimal', blur=False)
    self.assertEqual(config['launcher'],
                     {'icon_theme': launcher_checks.ICON_THEME,
                      'blur': False})
    self.assertEqual(launcher_checks.launcher_config()['launcher']['style'],
                     'classic')

if __name__ == '__main__':
  unittest.main()

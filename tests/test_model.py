import tempfile
import unittest
from pathlib import Path
from nexoraplay.model import folder_media, format_time


class ModelTests(unittest.TestCase):
    def test_times(self):
        for value, expected in [(None, '0:00'), (-3, '0:00'), (61.9, '1:01'), (3601, '1:00:01'), ('bad', '0:00')]:
            with self.subTest(value=value):
                self.assertEqual(format_time(value), expected)

    def test_folder_filter(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            for name in ['z.MKV', 'A.flac', 'b.txt', 'c.mp4']:
                (root / name).touch()
            (root / 'nested.mp4').mkdir()
            self.assertEqual([p.name for p in folder_media(root)], ['A.flac', 'c.mp4', 'z.MKV'])

if __name__ == '__main__':
    unittest.main()

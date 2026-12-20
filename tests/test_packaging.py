import configparser
from pathlib import Path
import subprocess
import sys
import unittest

ROOT = Path(__file__).resolve().parent.parent


class PackagingTests(unittest.TestCase):
    def test_desktop_entry(self):
        desktop = configparser.ConfigParser(interpolation=None)
        desktop.read(ROOT / 'data/io.github.loukiz123_maker.NexoraPlay.desktop', encoding='utf-8')
        entry = desktop['Desktop Entry']
        self.assertEqual(entry['Terminal'], 'false')
        self.assertIn('%F', entry['Exec'])
        self.assertIn('video/mp4;', entry['MimeType'])
        self.assertIn('audio/flac;', entry['MimeType'])
        self.assertTrue((ROOT / 'data' / (entry['Icon'] + '.svg')).exists())

    def test_missing_qt_explains_problem(self):
        result = subprocess.run([sys.executable, '-S', '-m', 'nexoraplay'], cwd=ROOT,
                                capture_output=True, text=True, timeout=10)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('PySide6', result.stderr)

    def test_installer_syntax(self):
        subprocess.run(['sh', '-n', str(ROOT / 'install.sh')], check=True)

if __name__ == '__main__':
    unittest.main()

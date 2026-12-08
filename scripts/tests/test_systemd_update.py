"""Opt-in real user-manager checks; only uniquely named disposable units are touched."""
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest
import uuid


@unittest.skipUnless(
    os.environ.get('PULLBOARD_SYSTEMD_TESTS') == '1' and shutil.which('systemctl'),
    'set PULLBOARD_SYSTEMD_TESTS=1 with an available systemd user manager',
)
class QueuedUpdateTests(unittest.TestCase):
    @unittest.skipUnless(shutil.which('podman'), 'Podman unavailable')
    def test_pending_quadlet_uses_regenerated_container_arguments(self):
        image = 'ghcr.io/pbrezina/pullboard:nightly'
        if subprocess.run(['podman', 'image', 'exists', image], capture_output=True).returncode:
            self.skipTest('cached PullBoard nightly image unavailable; this test never pulls')
        name = 'pullboard-quadlet-update-test-' + uuid.uuid4().hex
        runtime = Path(os.environ['XDG_RUNTIME_DIR']) / 'systemd/user'
        runtime.mkdir(parents=True, exist_ok=True)
        sources = Path.home() / '.config/containers/systemd'
        sources.mkdir(parents=True, exist_ok=True)
        source = sources / (name + '.container')
        update = runtime / (name + '-update.service')
        with tempfile.TemporaryDirectory(prefix=name + '-', dir='/tmp/opencode') as temporary:
            worker = Path(temporary) / 'worker.py'
            unit = (
                '[Unit]\n'
                f'Requires={update.name}\nAfter={update.name}\n'
                '[Container]\n'
                f'ContainerName={name}\nImage={image}\nPull=never\n'
                'Network=none\nReadOnly=true\nDropCapability=all\nNoNewPrivileges=true\n'
                'Entrypoint=/bin/sleep\nExec=60\nEnvironment=PULLBOARD_TEST_GENERATION=old\n'
            )
            candidate = unit.replace('PULLBOARD_TEST_GENERATION=old', 'PULLBOARD_TEST_GENERATION=new')
            worker.write_text(
                'from pathlib import Path\nimport subprocess\n'
                f'Path({str(source)!r}).write_text({candidate!r})\n'
                'subprocess.run(["systemctl", "--user", "daemon-reload"], check=True)\n'
            )
            source.write_text(unit)
            update.write_text('[Service]\nType=oneshot\n'
                              f'ExecStart=/usr/bin/python3 "{worker}"\nTimeoutStartSec=30\n')
            try:
                subprocess.run(['systemctl', '--user', 'daemon-reload'], check=True, timeout=45)
                subprocess.run(['systemctl', '--user', 'start', name + '.service'],
                               check=True, capture_output=True, timeout=45)
                environment = subprocess.check_output(
                    ['podman', 'inspect', name, '--format={{json .Config.Env}}'], text=True)
                self.assertIn('PULLBOARD_TEST_GENERATION=new', environment)
                self.assertNotIn('PULLBOARD_TEST_GENERATION=old', environment)
            finally:
                subprocess.run(['systemctl', '--user', 'stop', name + '.service', update.name],
                               capture_output=True, timeout=45)
                source.unlink(missing_ok=True)
                update.unlink(missing_ok=True)
                subprocess.run(['systemctl', '--user', 'daemon-reload'], check=True, timeout=45)

    def test_pending_start_uses_regenerated_command_and_rechecks_on_restart(self):
        name = 'pullboard-update-test-' + uuid.uuid4().hex
        directory = Path(os.environ['XDG_RUNTIME_DIR']) / 'systemd/user'
        directory.mkdir(parents=True, exist_ok=True)
        main = directory / (name + '.service')
        update = directory / (name + '-update.service')
        with tempfile.TemporaryDirectory(prefix=name + '-', dir='/tmp/opencode') as temporary:
            work = Path(temporary)
            old = work / 'old'
            new = work / 'new'
            count = work / 'count'
            worker = work / 'update.py'
            prefix = (
                '[Unit]\n'
                f'Requires={update.name}\nAfter={update.name}\n'
                '[Service]\nType=oneshot\nRemainAfterExit=yes\n'
            )
            candidate = prefix + f'ExecStart=/usr/bin/touch "{new}"\n'
            worker.write_text(
                'from pathlib import Path\nimport subprocess\n'
                f'count = Path({str(count)!r})\n'
                'count.write_text(str(int(count.read_text()) + 1) if count.exists() else "1")\n'
                f'unit = Path({str(main)!r})\n'
                f'unit.write_text({candidate!r})\n'
                'subprocess.run(["systemctl", "--user", "daemon-reload"], check=True)\n'
            )
            main.write_text(prefix + f'ExecStart=/usr/bin/touch "{old}"\n')
            update.write_text(
                '[Service]\nType=oneshot\n'
                f'ExecStart=/usr/bin/python3 "{worker}"\nTimeoutStartSec=30\n'
            )

            def manager(*args):
                return subprocess.run(
                    ['systemctl', '--user', *args], check=True,
                    capture_output=True, text=True, timeout=45,
                )

            try:
                manager('daemon-reload')
                manager('start', main.name)
                self.assertTrue(new.exists())
                self.assertFalse(old.exists())
                self.assertEqual(count.read_text(), '1')
                manager('restart', main.name)
                self.assertEqual(count.read_text(), '2')
            finally:
                subprocess.run(
                    ['systemctl', '--user', 'stop', main.name, update.name],
                    capture_output=True, timeout=45,
                )
                main.unlink(missing_ok=True)
                update.unlink(missing_ok=True)
                manager('daemon-reload')
